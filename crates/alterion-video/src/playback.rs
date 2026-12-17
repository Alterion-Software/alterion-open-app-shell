//! The playback engine, without a window: threads, clock, trim, loop and
//! the state machine. [`crate::VideoPlayer`] wraps it for gpui, and tests
//! drive it directly with made up instants.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::audio::{AudioOutput, AudioShared, open_output};
use crate::backend::{AudioSpec, HardwareDecode, MediaBackend, SeekMode, default_backend};
use crate::clock::{Envelope, PlaybackClock, pick_frame};
use crate::error::{Error, Result};
use crate::frame::VideoFrame;
use crate::geometry::{Composition, ObjectFit, decode_size, fit_rect};
use crate::info::MediaInfo;
use crate::worker::{AudioWorker, RenderHint, VideoState, VideoWorker};

/// How a [`Playback`] is set up.
#[derive(Clone)]
pub struct PlaybackOptions {
    /// What decodes the file.
    pub backend: Arc<dyn MediaBackend>,
    /// Whether to open the audio device. Off, the clip plays silently on
    /// the wall clock, which is what tests and thumbnail strips want.
    pub audio: bool,
    /// Whether to try the platform's hardware decoder.
    pub hardware: HardwareDecode,
}

impl Default for PlaybackOptions {
    fn default() -> Self {
        Self { backend: default_backend(), audio: true, hardware: HardwareDecode::Auto }
    }
}

/// Where playback stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    /// Not advancing. A freshly opened clip starts here.
    Paused,
    /// Advancing.
    Playing,
    /// Reached the trim end without looping. Playing again starts over.
    Ended,
}

/// Something the host may want to react to.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// The file was probed and decoding has started.
    Ready(MediaInfo),
    /// Play, pause or end.
    StateChanged(PlaybackState),
    /// Playing, but the picture decoder has fallen behind (or a seek is
    /// still landing). `false` when it has caught up.
    Buffering(bool),
    /// A seek landed, at this position.
    Seeked(Duration),
    /// The trim end was reached and playback went back to the trim start.
    Looped,
    /// The trim end was reached and playback stopped.
    Ended,
    /// Decoding failed. Playback stops being useful after a video error.
    Error(Error),
    /// The clip has sound but no device could play it, so it plays silent.
    AudioUnavailable(Error),
}

/// What the display needs from one tick.
pub struct Tick {
    /// A frame to show now, replacing the one on screen.
    pub frame: Option<VideoFrame>,
    /// How long until the next tick has something to do.
    pub wake: Duration,
}

/// Where and how the picture is painted, in device pixels, as reported by
/// the element. The decoder scales to it, and turns the picture when the
/// box is rotated.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SurfaceGeometry {
    /// Box width in device pixels.
    pub width: f32,
    /// Box height in device pixels.
    pub height: f32,
    /// How the picture fills the box.
    pub fit: ObjectFit,
    /// Corner radius in device pixels.
    pub radius: f32,
    /// Clockwise rotation of the box in degrees.
    pub degrees: f32,
}

impl SurfaceGeometry {
    /// Whether the box is turned by anything gpui cannot paint directly.
    pub fn is_rotated(&self) -> bool {
        let turn = self.degrees.rem_euclid(360.0);
        turn > 0.01 && turn < 359.99
    }
}

struct AudioPipeline {
    shared: Arc<AudioShared>,
    // Field order is drop order: the device stops before the decoder.
    _output: AudioOutput,
    _worker: AudioWorker,
}

#[derive(Debug, Clone, Copy)]
struct PendingSeek {
    target: Duration,
    mode: SeekMode,
}

#[derive(Debug, Clone, Copy)]
struct Shown {
    pts: Duration,
    duration: Duration,
}

/// The shortest and longest a tick sleeps while frames are flowing.
const MIN_WAKE: Duration = Duration::from_millis(2);
const MAX_WAKE: Duration = Duration::from_millis(40);
/// While a seek or a step is landing, look often.
const SEEK_WAKE: Duration = Duration::from_millis(4);
/// Paused with nothing pending, only errors can arrive.
const IDLE_WAKE: Duration = Duration::from_millis(100);

/// Plays one file.
pub struct Playback {
    path: PathBuf,
    info: MediaInfo,
    clock: Arc<Mutex<PlaybackClock>>,
    video: Option<VideoWorker>,
    audio: Option<AudioPipeline>,
    state: PlaybackState,
    seeking: Option<PendingSeek>,
    shown: Option<Shown>,
    step_pending: bool,
    audio_stale: bool,
    buffering: bool,
    trim_start: Duration,
    trim_end: Option<Duration>,
    fade_in: Duration,
    fade_out: Duration,
    looping: bool,
    rate: f64,
    geometry: Option<SurfaceGeometry>,
    starts: Vec<Duration>,
    events: Vec<PlayerEvent>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic on a worker thread poisons the lock; the data is still a
    // consistent queue, so playback carries on rather than cascading.
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Playback {
    /// Probes `path` and starts decoding it, paused at the start.
    pub fn open(path: impl AsRef<Path>, options: PlaybackOptions) -> Result<Self> {
        let info = options.backend.probe(path.as_ref())?;
        Ok(Self::with_info(path, info, options))
    }

    /// Starts decoding a file that was already probed, which lets a host
    /// probe on a background thread and build the player on its own.
    pub fn with_info(path: impl AsRef<Path>, info: MediaInfo, options: PlaybackOptions) -> Self {
        let path = path.as_ref().to_owned();
        let clock = Arc::new(Mutex::new(PlaybackClock::new(Instant::now())));
        let video = info
            .video
            .as_ref()
            .map(|_| VideoWorker::spawn(Arc::clone(&options.backend), path.clone(), options.hardware));
        let mut events = vec![PlayerEvent::Ready(info.clone())];

        let audio = if options.audio && info.audio.is_some() {
            let shared = Arc::new(AudioShared::new(Arc::clone(&clock)));
            match open_output(Arc::clone(&shared)) {
                Ok(output) => {
                    let spec = AudioSpec {
                        sample_rate: output.sample_rate,
                        channels: output.channels,
                        speed: 1.0,
                    };
                    let worker =
                        AudioWorker::spawn(Arc::clone(&options.backend), path.clone(), spec, Arc::clone(&shared));
                    Some(AudioPipeline { shared, _output: output, _worker: worker })
                }
                Err(error) => {
                    events.push(PlayerEvent::AudioUnavailable(error));
                    None
                }
            }
        } else {
            None
        };

        let playback = Self {
            path,
            info,
            clock,
            video,
            audio,
            state: PlaybackState::Paused,
            seeking: None,
            shown: None,
            step_pending: false,
            audio_stale: false,
            buffering: false,
            trim_start: Duration::ZERO,
            trim_end: None,
            fade_in: Duration::ZERO,
            fade_out: Duration::ZERO,
            looping: false,
            rate: 1.0,
            geometry: None,
            starts: Vec::new(),
            events,
        };
        playback.update_envelope();
        playback
    }

    /// The file being played.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What the probe found.
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// Where playback stands.
    pub fn state(&self) -> PlaybackState {
        self.state
    }

    /// Whether the clock is advancing.
    pub fn is_playing(&self) -> bool {
        self.state == PlaybackState::Playing
    }

    /// Whether the picture has fallen behind while playing.
    pub fn is_buffering(&self) -> bool {
        self.buffering
    }

    /// Whether sound is coming out of a device (and so drives the clock).
    pub fn has_audio_output(&self) -> bool {
        self.audio.is_some()
    }

    /// Whether the platform's hardware decoder is in use.
    pub fn is_hardware_decoding(&self) -> bool {
        self.video.as_ref().is_some_and(|video| lock(&video.shared.state).hardware)
    }

    /// The file's whole length, when the container states it.
    pub fn duration(&self) -> Option<Duration> {
        self.info.duration
    }

    /// Where playback ends: the trim end, or the file's end.
    pub fn end(&self) -> Option<Duration> {
        match (self.trim_end, self.info.duration) {
            (Some(trim), Some(file)) => Some(trim.min(file)),
            (trim, file) => trim.or(file),
        }
    }

    /// The trim points.
    pub fn trim(&self) -> (Duration, Option<Duration>) {
        (self.trim_start, self.trim_end)
    }

    /// The current position. While a seek is landing it is the target, so
    /// a scrubber does not jump back while it waits.
    pub fn position(&self, at: Instant) -> Duration {
        if let Some(seek) = self.seeking {
            return seek.target;
        }
        let now = lock(&self.clock).now(at).max(self.trim_start);
        match self.end() {
            Some(end) => now.min(end),
            None => now,
        }
    }

    /// The start time of the frame on screen.
    pub fn shown_frame_time(&self) -> Option<Duration> {
        self.shown.map(|shown| shown.pts)
    }

    /// The playback rate.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Whether playback goes back to the trim start at the end.
    pub fn is_looping(&self) -> bool {
        self.looping
    }

    /// The fade lengths.
    pub fn fades(&self) -> (Duration, Duration) {
        (self.fade_in, self.fade_out)
    }

    /// The fade curve, for the picture's opacity.
    pub fn envelope(&self) -> Envelope {
        Envelope { start: self.trim_start, end: self.end(), fade_in: self.fade_in, fade_out: self.fade_out }
    }

    /// Events since the last call.
    pub fn take_events(&mut self) -> Vec<PlayerEvent> {
        std::mem::take(&mut self.events)
    }

    fn set_state(&mut self, state: PlaybackState) {
        if self.state != state {
            self.state = state;
            self.events.push(PlayerEvent::StateChanged(state));
        }
    }

    fn set_audio_playing(&self, playing: bool) {
        if let Some(audio) = &self.audio {
            lock(&audio.shared.state).playing = playing;
        }
    }

    fn seek_audio(&mut self, target: Duration) {
        if let Some(audio) = &self.audio {
            let mut state = lock(&audio.shared.state);
            state.flush();
            state.pending_seek = Some(target);
            drop(state);
            audio.shared.wake.notify_all();
        }
        self.audio_stale = false;
    }

    /// Starts or resumes. From the end, starts over at the trim start.
    pub fn play(&mut self, at: Instant) {
        if self.state == PlaybackState::Playing {
            return;
        }
        let at_end = self.end().is_some_and(|end| self.position(at) >= end);
        if self.state == PlaybackState::Ended || at_end {
            self.seek(self.trim_start, SeekMode::Accurate, at);
        }
        if self.audio_stale {
            let position = self.position(at);
            self.seek_audio(position);
        }
        lock(&self.clock).start(at);
        self.set_audio_playing(true);
        self.set_state(PlaybackState::Playing);
    }

    /// Pauses, holding the frame on screen.
    pub fn pause(&mut self, at: Instant) {
        if self.state != PlaybackState::Playing {
            return;
        }
        lock(&self.clock).stop(at);
        self.set_audio_playing(false);
        self.set_buffering(false);
        self.set_state(PlaybackState::Paused);
    }

    /// Play if paused, pause if playing.
    pub fn toggle(&mut self, at: Instant) {
        if self.is_playing() { self.pause(at) } else { self.play(at) }
    }

    /// Pauses and goes back to the trim start.
    pub fn stop(&mut self, at: Instant) {
        self.pause(at);
        self.seek(self.trim_start, SeekMode::Accurate, at);
    }

    /// Moves to `target`, clamped to the trim range.
    pub fn seek(&mut self, target: Duration, mode: SeekMode, at: Instant) {
        let mut target = target.max(self.trim_start);
        if let Some(end) = self.end() {
            target = target.min(end);
        }
        lock(&self.clock).set_position(target, at);
        self.step_pending = false;
        if self.state == PlaybackState::Ended {
            self.set_state(PlaybackState::Paused);
        }
        self.seek_audio(target);
        match &self.video {
            Some(video) => {
                lock(&video.shared.state).seek(target, mode);
                video.shared.wake.notify_all();
                self.seeking = Some(PendingSeek { target, mode });
            }
            None => self.events.push(PlayerEvent::Seeked(target)),
        }
    }

    /// Shows the next frame, or the previous one, and pauses.
    pub fn step(&mut self, forward: bool, at: Instant) {
        self.pause(at);
        if forward {
            self.step_pending = true;
            return;
        }
        let frame = self.info.video.as_ref().map_or(Duration::ZERO, |video| video.frame_duration());
        let current = self.shown.map_or(self.position(at), |shown| shown.pts);
        // Landing a hair inside the previous frame's span picks that frame.
        let target = current.saturating_sub(frame / 2);
        self.seek(target, SeekMode::Accurate, at);
    }

    /// Sets the speed, 0.25 to 4. Sound follows at a different pitch.
    pub fn set_rate(&mut self, rate: f64, at: Instant) {
        let rate = rate.clamp(0.25, 4.0);
        if (rate - self.rate).abs() < f64::EPSILON {
            return;
        }
        self.rate = rate;
        lock(&self.clock).set_rate(rate, at);
        let position = self.position(at);
        if let Some(audio) = &self.audio {
            let mut state = lock(&audio.shared.state);
            state.flush();
            state.pending_speed = Some(rate);
            state.pending_seek = Some(position);
            drop(state);
            audio.shared.wake.notify_all();
        }
    }

    /// Whether to go back to the trim start at the end.
    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
    }

    /// Sets the trim points, PowerPoint's Trim Video. A position outside
    /// the new range moves to its start.
    pub fn set_trim(&mut self, start: Duration, end: Option<Duration>, at: Instant) {
        let end = end.filter(|end| *end > start);
        self.trim_start = start;
        self.trim_end = end;
        self.update_envelope();
        let position = lock(&self.clock).now(at);
        let outside = position < start || self.end().is_some_and(|end| position > end);
        if outside {
            self.seek(start, SeekMode::Accurate, at);
        }
    }

    /// Sets the fade in and fade out lengths.
    pub fn set_fades(&mut self, fade_in: Duration, fade_out: Duration) {
        self.fade_in = fade_in;
        self.fade_out = fade_out;
        self.update_envelope();
    }

    fn update_envelope(&self) {
        if let Some(audio) = &self.audio {
            lock(&audio.shared.state).envelope = self.envelope();
        }
    }

    /// Sets the volume, 0 to 1.
    pub fn set_volume(&mut self, volume: f32) {
        if let Some(audio) = &self.audio {
            lock(&audio.shared.state).volume = volume.clamp(0.0, 1.0);
        }
    }

    /// Mutes or unmutes without touching the volume.
    pub fn set_muted(&mut self, muted: bool) {
        if let Some(audio) = &self.audio {
            lock(&audio.shared.state).muted = muted;
        }
    }

    /// Tells the decoder where the picture is painted. A paused picture is
    /// decoded again at the new size, so going full screen while paused
    /// does not leave a blurry frame up.
    pub fn set_geometry(&mut self, geometry: SurfaceGeometry, at: Instant) {
        if self.geometry == Some(geometry) {
            return;
        }
        let Some(video_info) = &self.info.video else { return };
        self.geometry = Some(geometry);
        let image = fit_rect(geometry.width, geometry.height, video_info.display_aspect(), geometry.fit);
        let hint = RenderHint {
            size: Some(decode_size((image.width, image.height), video_info.display_size())),
            composition: geometry.is_rotated().then_some(Composition {
                box_width: geometry.width,
                box_height: geometry.height,
                image,
                radius: geometry.radius,
                degrees: geometry.degrees,
            }),
        };
        if let Some(video) = &self.video {
            lock(&video.shared.state).hint = hint;
        }
        // Only a paused clip is decoded again: an ended one would be moved
        // out of its ended state by the seek.
        let idle = self.state == PlaybackState::Paused && self.seeking.is_none() && !self.step_pending;
        if let (true, Some(shown)) = (idle, self.shown) {
            self.seek(shown.pts, SeekMode::Accurate, at);
        }
    }

    fn set_buffering(&mut self, buffering: bool) {
        if self.buffering != buffering {
            self.buffering = buffering;
            self.events.push(PlayerEvent::Buffering(buffering));
        }
    }

    fn show(&mut self, frame: VideoFrame) -> VideoFrame {
        self.shown = Some(Shown { pts: frame.pts, duration: frame.duration });
        frame
    }

    /// Advances playback to `at`: lands seeks, picks the frame that is due,
    /// drops late ones, and notices the end. Call it whenever the returned
    /// wake time passes, and whenever the host is about to paint.
    pub fn tick(&mut self, at: Instant) -> Tick {
        if let Some(audio) = &self.audio
            && let Some(error) = lock(&audio.shared.state).error.take()
        {
            self.events.push(PlayerEvent::Error(error));
        }
        let mut frame = None;
        let mut wake = if self.is_playing() { MAX_WAKE } else { IDLE_WAKE };

        if let Some(video) = &self.video {
            let shared = Arc::clone(&video.shared);
            let mut state = lock(&shared.state);
            if let Some(error) = state.error.take() {
                self.events.push(PlayerEvent::Error(error));
            }
            frame = self.take_frame(&mut state, at, &mut wake);
            drop(state);
            shared.wake.notify_all();
        }

        if self.is_playing() {
            self.check_end(at);
        }
        if self.seeking.is_some() || self.step_pending {
            wake = SEEK_WAKE;
        }
        let frame = frame.map(|frame| self.show(frame));
        Tick { frame, wake }
    }

    fn take_frame(&mut self, state: &mut VideoState, at: Instant, wake: &mut Duration) -> Option<VideoFrame> {
        if let Some(seek) = self.seeking {
            let Some(frame) = state.frames.pop_front() else {
                if state.eof {
                    // A seek past the last frame: nothing new to show.
                    self.seeking = None;
                    self.events.push(PlayerEvent::Seeked(seek.target));
                }
                return None;
            };
            let landed = match seek.mode {
                SeekMode::Accurate => seek.target,
                SeekMode::Keyframe => frame.pts.max(self.trim_start),
            };
            lock(&self.clock).set_position(landed, at);
            if landed != seek.target {
                self.seek_audio(landed);
            }
            self.seeking = None;
            self.events.push(PlayerEvent::Seeked(landed));
            return Some(frame);
        }
        if self.step_pending {
            let frame = state.frames.pop_front()?;
            self.step_pending = false;
            lock(&self.clock).set_position(frame.pts.max(self.trim_start), at);
            // The device was flushed by nothing, so its queue is ahead.
            self.audio_stale = true;
            return Some(frame);
        }
        if self.shown.is_none() {
            // Nothing on screen yet: show the first frame even when paused,
            // so a clip opens on its picture and not on black.
            return state.frames.pop_front();
        }
        if !self.is_playing() {
            return None;
        }

        let now = lock(&self.clock).now(at);
        let end = self.end();
        self.starts.clear();
        self.starts.extend(
            state
                .frames
                .iter()
                .map(|frame| frame.pts)
                .take_while(|pts| end.is_none_or(|end| *pts < end)),
        );
        let pick = pick_frame(&self.starts, now);
        *wake = pick.wait.unwrap_or(MAX_WAKE / 4).clamp(MIN_WAKE, MAX_WAKE);
        pick.show?;
        for _ in 0..pick.late {
            if let Some(late) = state.frames.pop_front() {
                state.returned.give(late.data);
            }
        }
        // The due frame is now at the front.
        state.frames.pop_front()
    }

    fn check_end(&mut self, at: Instant) {
        let now = lock(&self.clock).now(at);
        let (video_done, starving) = match &self.video {
            Some(video) => {
                let state = lock(&video.shared.state);
                let empty = state.frames.is_empty();
                let behind = self.shown.is_none_or(|shown| now >= shown.pts + shown.duration);
                (state.eof && empty, empty && !state.eof && behind)
            }
            None => (true, false),
        };
        let audio_done = self.audio.as_ref().is_none_or(|audio| lock(&audio.shared.state).drained());
        let past_end = self.end().is_some_and(|end| now >= end);
        let shown_over = self.shown.is_none_or(|shown| now >= shown.pts + shown.duration);
        let streams_over = video_done && audio_done && shown_over && self.seeking.is_none();

        if past_end || streams_over {
            if self.looping {
                self.seek(self.trim_start, SeekMode::Accurate, at);
                self.events.push(PlayerEvent::Looped);
            } else {
                lock(&self.clock).stop(at);
                self.set_audio_playing(false);
                self.set_buffering(false);
                self.set_state(PlaybackState::Ended);
                self.events.push(PlayerEvent::Ended);
            }
            return;
        }
        self.set_buffering(starving || self.seeking.is_some());
    }
}
