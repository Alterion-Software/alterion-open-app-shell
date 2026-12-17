//! Sound output through cpal, and the queue the audio decoder fills.
//!
//! The device callback is the master clock: each time it fills a buffer it
//! tells the [`PlaybackClock`] which media time is about to be heard and
//! when. The callback runs on a real-time thread, so it never allocates or
//! frees: spent chunk storage goes back to the decoder thread for reuse.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use crate::clock::{Envelope, PlaybackClock};
use crate::error::{Error, Result};
use crate::frame::AudioChunk;

/// What the decoder thread, the device callback and the player share.
pub(crate) struct AudioState {
    pub chunks: VecDeque<AudioChunk>,
    /// Frames of the front chunk already played.
    pub offset: usize,
    /// Storage of played chunks, waiting to be refilled.
    pub spent: Vec<Vec<f32>>,
    /// Bumped by every flush, so a chunk decoded for an old position is
    /// recognised and thrown away.
    pub epoch: u64,
    pub pending_seek: Option<Duration>,
    pub pending_speed: Option<f64>,
    pub playing: bool,
    pub volume: f32,
    pub muted: bool,
    pub envelope: Envelope,
    /// The decoder has reached the end of the stream for this epoch.
    pub finished: bool,
    pub error: Option<Error>,
    pub shutdown: bool,
}

impl AudioState {
    /// Seconds of media waiting to be played.
    pub fn buffered(&self) -> f64 {
        match (self.chunks.front(), self.chunks.back()) {
            (Some(front), Some(back)) => {
                let played = self.offset as f64 * front.media_per_frame;
                (back.end().as_secs_f64() - front.pts.as_secs_f64() - played).max(0.0)
            }
            _ => 0.0,
        }
    }

    /// Drops everything queued and starts a new epoch.
    pub fn flush(&mut self) {
        for chunk in self.chunks.drain(..) {
            self.spent.push(chunk.samples);
        }
        self.offset = 0;
        self.epoch += 1;
        self.finished = false;
    }

    /// Whether every sample there will be has been played.
    pub fn drained(&self) -> bool {
        self.finished && self.chunks.is_empty()
    }
}

pub(crate) struct AudioShared {
    pub state: Mutex<AudioState>,
    pub wake: Condvar,
    pub clock: Arc<Mutex<PlaybackClock>>,
}

impl AudioShared {
    pub fn new(clock: Arc<Mutex<PlaybackClock>>) -> Self {
        Self {
            state: Mutex::new(AudioState {
                chunks: VecDeque::new(),
                offset: 0,
                spent: Vec::new(),
                epoch: 0,
                pending_seek: None,
                pending_speed: None,
                playing: false,
                volume: 1.0,
                muted: false,
                envelope: Envelope::default(),
                finished: false,
                error: None,
                shutdown: false,
            }),
            wake: Condvar::new(),
            clock,
        }
    }
}

/// An open output stream. Dropping it stops the callback.
pub(crate) struct AudioOutput {
    _stream: cpal::Stream,
    pub sample_rate: u32,
    pub channels: u16,
}

/// Opens the default output device and starts its callback, which plays
/// whatever `shared` holds.
pub(crate) fn open_output(shared: Arc<AudioShared>) -> Result<AudioOutput> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| Error::Audio("there is no default output device".to_owned()))?;
    let supported = device.default_output_config().map_err(|error| Error::Audio(error.to_string()))?;
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, shared),
        SampleFormat::I16 => build::<i16>(&device, &config, shared),
        SampleFormat::U16 => build::<u16>(&device, &config, shared),
        SampleFormat::I32 => build::<i32>(&device, &config, shared),
        other => Err(Error::Audio(format!("the device wants {other} samples"))),
    }?;
    stream.play().map_err(|error| Error::Audio(error.to_string()))?;
    Ok(AudioOutput { _stream: stream, sample_rate: config.sample_rate, channels: config.channels })
}

fn build<T>(device: &cpal::Device, config: &cpal::StreamConfig, shared: Arc<AudioShared>) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels.max(1));
    let errors = Arc::clone(&shared);
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                let timestamp = info.timestamp();
                let latency = timestamp.playback.duration_since(timestamp.callback);
                fill(out, channels, &shared, Instant::now() + latency);
            },
            move |error| {
                if let Ok(mut state) = errors.state.lock() {
                    state.error = Some(Error::Audio(error.to_string()));
                }
            },
            None,
        )
        .map_err(|error| Error::Audio(error.to_string()))
}

/// Fills one device buffer. The first sample written is heard at `heard_at`.
pub(crate) fn fill<T>(out: &mut [T], channels: usize, shared: &AudioShared, heard_at: Instant)
where
    T: SizedSample + FromSample<f32>,
{
    let silence = T::from_sample(0.0f32);
    let Ok(mut state) = shared.state.lock() else {
        out.fill(silence);
        return;
    };
    if !state.playing {
        out.fill(silence);
        return;
    }
    let base_gain = if state.muted { 0.0 } else { state.volume };
    let end = state.envelope.end.map(|end| end.as_secs_f64());
    let mut first: Option<f64> = None;
    let mut written_end = 0.0;
    let mut past_end = false;

    for frame in out.chunks_mut(channels) {
        // Retire finished chunks; their storage goes back to the decoder.
        while state.chunks.front().is_some_and(|chunk| state.offset >= chunk.frames()) {
            if let Some(chunk) = state.chunks.pop_front() {
                state.spent.push(chunk.samples);
            }
            state.offset = 0;
        }
        let offset = state.offset;
        let Some(chunk) = state.chunks.front() else {
            frame.fill(silence);
            continue;
        };
        let at = chunk.pts.as_secs_f64() + offset as f64 * chunk.media_per_frame;
        if end.is_some_and(|end| at >= end) {
            // Past the trim end: nothing more is heard from this position.
            past_end = true;
            frame.fill(silence);
            continue;
        }
        let gain = base_gain * state.envelope.gain(Duration::from_secs_f64(at));
        let source_channels = usize::from(chunk.channels.max(1));
        let samples = &chunk.samples[offset * source_channels..(offset + 1) * source_channels];
        for (index, slot) in frame.iter_mut().enumerate() {
            let sample = samples.get(index).copied().unwrap_or(0.0);
            *slot = T::from_sample(sample * gain);
        }
        written_end = at + chunk.media_per_frame;
        first.get_or_insert(at);
        state.offset += 1;
    }

    let drained = state.drained();
    drop(state);
    if let Ok(mut clock) = shared.clock.lock() {
        match first {
            Some(first) => clock.sync_audio(
                Duration::from_secs_f64(first),
                heard_at,
                Duration::from_secs_f64(written_end),
            ),
            // The sound is over for good, or trimmed off, so the clock runs
            // on alone; holding it at the last sample would never reach the
            // end and the clip would never finish.
            None if drained || past_end => clock.release_audio(),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk(start_ms: u64, frames: usize, value: f32) -> AudioChunk {
        AudioChunk {
            pts: Duration::from_millis(start_ms),
            samples: vec![value; frames * 2],
            channels: 2,
            media_per_frame: 1.0 / 1000.0,
        }
    }

    fn shared() -> AudioShared {
        let shared = AudioShared::new(Arc::new(Mutex::new(PlaybackClock::new(Instant::now()))));
        shared.state.lock().unwrap().playing = true;
        shared
    }

    #[test]
    fn the_callback_plays_through_chunks_and_reports_to_the_clock() {
        let shared = shared();
        let now = Instant::now();
        {
            let mut clock = shared.clock.lock().unwrap();
            clock.start(now);
        }
        {
            let mut state = shared.state.lock().unwrap();
            state.chunks.push_back(chunk(0, 3, 0.5));
            state.chunks.push_back(chunk(3, 3, 0.25));
            state.volume = 0.5;
        }
        let mut out = [0.0f32; 8];
        fill(&mut out, 2, &shared, now);
        assert_eq!(out, [0.25, 0.25, 0.25, 0.25, 0.25, 0.25, 0.125, 0.125]);
        let state = shared.state.lock().unwrap();
        assert_eq!(state.chunks.len(), 1);
        assert_eq!(state.offset, 1);
        assert_eq!(state.spent.len(), 1);
        drop(state);
        // The device ran 4 ms of media; the clock may not pass that.
        let clock = shared.clock.lock().unwrap();
        assert_eq!(clock.now(now + Duration::from_secs(1)), Duration::from_millis(4));
    }

    #[test]
    fn paused_or_muted_output_is_silent() {
        let shared = shared();
        shared.state.lock().unwrap().chunks.push_back(chunk(0, 4, 1.0));
        shared.state.lock().unwrap().muted = true;
        let mut out = [9.0f32; 4];
        fill(&mut out, 2, &shared, Instant::now());
        assert_eq!(out, [0.0; 4]);
        shared.state.lock().unwrap().playing = false;
        let mut out = [9i16; 4];
        fill(&mut out, 2, &shared, Instant::now());
        assert_eq!(out, [0; 4]);
        // Pausing does not consume anything.
        assert_eq!(shared.state.lock().unwrap().offset, 2);
    }

    #[test]
    fn nothing_past_the_trim_end_is_heard() {
        let shared = shared();
        {
            let mut state = shared.state.lock().unwrap();
            state.chunks.push_back(chunk(0, 4, 1.0));
            state.envelope.end = Some(Duration::from_millis(2));
        }
        let mut out = [9.0f32; 8];
        fill(&mut out, 2, &shared, Instant::now());
        assert_eq!(out, [1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_flush_recycles_and_counts_epochs() {
        let shared = shared();
        let mut state = shared.state.lock().unwrap();
        state.chunks.push_back(chunk(0, 500, 1.0));
        state.chunks.push_back(chunk(500, 500, 1.0));
        assert!((state.buffered() - 1.0).abs() < 1e-9);
        state.finished = true;
        state.flush();
        assert_eq!(state.epoch, 1);
        assert_eq!(state.spent.len(), 2);
        assert!(!state.finished);
        assert_eq!(state.buffered(), 0.0);
    }
}
