//! The two decode threads: one fills the picture queue, one the sound queue.
//!
//! Both wait on a condition variable while their queue is full, and both
//! tag their output with the epoch they decoded it in. A seek bumps the
//! epoch under the lock, so anything decoded for the old position is
//! recognised and recycled instead of shown.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::audio::AudioShared;
use crate::backend::{AudioSpec, HardwareDecode, MediaBackend, SeekMode};
use crate::error::Error;
use crate::frame::{BufferPool, VideoFrame};
use crate::geometry::{Composition, compose};

/// Decoded frames are held up to roughly this many bytes. At 1080p that is
/// eight frames, at 4K the floor of two: enough to ride out a slow frame
/// without holding a quarter of a gigabyte of pixels.
const QUEUE_BYTES: usize = 96 * 1024 * 1024;
const MIN_FRAMES: usize = 2;
const MAX_FRAMES: usize = 8;

/// Sound is decoded this far ahead of the device. Sound is small, and a
/// deep queue rides out a busy decode thread without an audible gap.
const AUDIO_AHEAD: f64 = 0.5;

/// How the frames should come out: the size to decode to and, for a
/// rotated box, the composition to bake in.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct RenderHint {
    pub size: Option<(u32, u32)>,
    pub composition: Option<Composition>,
}

pub(crate) struct VideoState {
    pub frames: VecDeque<VideoFrame>,
    pub capacity: usize,
    pub epoch: u64,
    pub pending_seek: Option<(Duration, SeekMode)>,
    pub hint: RenderHint,
    /// Buffers of frames that were dropped, for the decoder to reuse.
    pub returned: BufferPool,
    pub eof: bool,
    pub error: Option<Error>,
    pub hardware: bool,
    pub shutdown: bool,
}

impl VideoState {
    /// Drops every queued frame and starts a new epoch at `target`.
    pub fn seek(&mut self, target: Duration, mode: SeekMode) {
        for frame in self.frames.drain(..) {
            self.returned.give(frame.data);
        }
        self.epoch += 1;
        self.pending_seek = Some((target, mode));
        self.eof = false;
    }
}

pub(crate) struct VideoShared {
    pub state: Mutex<VideoState>,
    pub wake: Condvar,
}

impl VideoShared {
    fn new() -> Self {
        Self {
            state: Mutex::new(VideoState {
                frames: VecDeque::new(),
                capacity: MAX_FRAMES,
                epoch: 0,
                pending_seek: None,
                hint: RenderHint::default(),
                returned: BufferPool::default(),
                eof: false,
                error: None,
                hardware: false,
                shutdown: false,
            }),
            wake: Condvar::new(),
        }
    }
}

/// A running picture decoder thread. Dropping it stops and joins the thread.
pub(crate) struct VideoWorker {
    pub shared: Arc<VideoShared>,
    thread: Option<JoinHandle<()>>,
}

impl VideoWorker {
    pub fn spawn(backend: Arc<dyn MediaBackend>, path: PathBuf, hardware: HardwareDecode) -> Self {
        let shared = Arc::new(VideoShared::new());
        let worker = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("alterion-video decode".to_owned())
            .spawn(move || run_video(&*backend, &path, hardware, &worker))
            .ok();
        Self { shared, thread }
    }
}

impl Drop for VideoWorker {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.shutdown = true;
        }
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Bakes the box's rotation and corners into the frame.
fn compose_frame(frame: VideoFrame, layout: &Composition, pool: &mut BufferPool) -> VideoFrame {
    let (width, height) = layout.output_size();
    let mut out = pool.take(width as usize * height as usize * 4);
    compose(&frame.data, frame.width, frame.height, layout, &mut out);
    pool.give(frame.data);
    VideoFrame { width, height, data: out, composed: true, ..frame }
}

fn run_video(backend: &dyn MediaBackend, path: &std::path::Path, hardware: HardwareDecode, shared: &VideoShared) {
    let mut decoder = match backend.open_video(path, hardware) {
        Ok(decoder) => decoder,
        Err(error) => {
            if let Ok(mut state) = shared.state.lock() {
                state.error = Some(error);
                state.eof = true;
            }
            return;
        }
    };
    let mut pool = BufferPool::default();
    loop {
        let (seek, epoch, hint) = {
            let Ok(mut state) = shared.state.lock() else { return };
            loop {
                if state.shutdown {
                    return;
                }
                if state.pending_seek.is_some() || (!state.eof && state.frames.len() < state.capacity) {
                    break;
                }
                state = match shared.wake.wait(state) {
                    Ok(state) => state,
                    Err(_) => return,
                };
            }
            pool.absorb(&mut state.returned);
            (state.pending_seek.take(), state.epoch, state.hint)
        };

        let result = match seek {
            Some((target, mode)) => decoder.seek(target, mode),
            None => Ok(()),
        };
        decoder.set_output_size(hint.size);
        let result = result.and_then(|()| decoder.next_frame(&mut pool));
        let hardware = decoder.is_hardware();

        let Ok(mut state) = shared.state.lock() else { return };
        state.hardware = hardware;
        if state.epoch != epoch {
            // A seek arrived while this frame was being decoded.
            if let Ok(Some(frame)) = result {
                pool.give(frame.data);
            }
            continue;
        }
        match result {
            Ok(Some(frame)) => {
                drop(state);
                let frame = match &hint.composition {
                    Some(layout) => compose_frame(frame, layout, &mut pool),
                    None => frame,
                };
                let Ok(mut state) = shared.state.lock() else { return };
                if state.epoch == epoch {
                    let bytes = frame.data.len().max(1);
                    state.capacity = (QUEUE_BYTES / bytes).clamp(MIN_FRAMES, MAX_FRAMES);
                    state.frames.push_back(frame);
                } else {
                    pool.give(frame.data);
                }
            }
            Ok(None) => state.eof = true,
            Err(error) => {
                state.error = Some(error);
                state.eof = true;
            }
        }
    }
}

/// A running sound decoder thread. Dropping it stops and joins the thread.
pub(crate) struct AudioWorker {
    shared: Arc<AudioShared>,
    thread: Option<JoinHandle<()>>,
}

impl AudioWorker {
    pub fn spawn(backend: Arc<dyn MediaBackend>, path: PathBuf, spec: AudioSpec, shared: Arc<AudioShared>) -> Self {
        let worker = Arc::clone(&shared);
        let thread = thread::Builder::new()
            .name("alterion-video audio".to_owned())
            .spawn(move || run_audio(&*backend, &path, spec, &worker))
            .ok();
        Self { shared, thread }
    }
}

impl Drop for AudioWorker {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.shutdown = true;
        }
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run_audio(backend: &dyn MediaBackend, path: &std::path::Path, spec: AudioSpec, shared: &AudioShared) {
    let mut decoder = match backend.open_audio(path, spec) {
        Ok(decoder) => decoder,
        Err(error) => {
            if let Ok(mut state) = shared.state.lock() {
                state.error = Some(error);
                state.finished = true;
            }
            return;
        }
    };
    loop {
        let (seek, speed, epoch, buffer) = {
            let Ok(mut state) = shared.state.lock() else { return };
            loop {
                if state.shutdown {
                    return;
                }
                let commanded = state.pending_seek.is_some() || state.pending_speed.is_some();
                if commanded || (!state.finished && state.buffered() < AUDIO_AHEAD) {
                    break;
                }
                // A timed wait rather than a notification from the device
                // callback, which should not be making system calls.
                state = match shared.wake.wait_timeout(state, Duration::from_millis(10)) {
                    Ok((state, _)) => state,
                    Err(_) => return,
                };
            }
            let buffer = state.spent.pop().unwrap_or_default();
            (state.pending_seek.take(), state.pending_speed.take(), state.epoch, buffer)
        };

        let mut result = Ok(());
        if let Some(speed) = speed {
            result = decoder.set_speed(speed);
        }
        if let Some(target) = seek {
            result = result.and_then(|()| decoder.seek(target));
        }
        let result = result.and_then(|()| decoder.next_chunk(buffer));

        let Ok(mut state) = shared.state.lock() else { return };
        if state.epoch != epoch {
            continue;
        }
        match result {
            Ok(Some(chunk)) => state.chunks.push_back(chunk),
            Ok(None) => state.finished = true,
            Err(error) => {
                state.error = Some(error);
                state.finished = true;
            }
        }
    }
}
