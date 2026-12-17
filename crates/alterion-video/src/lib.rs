//! Video playback for gpui, shared by the Alterion office apps.
//!
//! - [`VideoPlayer`] is a gpui entity that plays one file. Render it as a
//!   view, or place a [`video_surface`] element anywhere (a slide canvas, a
//!   full-screen show) and build controls around it.
//! - [`video_controls`] is the default control bar: play and pause, a
//!   scrubber, the time, and volume.
//! - [`probe`], [`thumbnail`] and [`Thumbnailer`] read files without a
//!   window, for import dialogs and slide thumbnails.
//! - [`Playback`] is the engine underneath, usable without gpui.
//!
//! Decoding runs on two background threads per player (picture and sound),
//! the audio device is the master clock, and the backend sits behind
//! [`MediaBackend`] so it can be replaced. The README explains the choice of
//! FFmpeg and what shipping it on Windows and macOS takes.

mod audio;
mod backend;
mod clock;
mod error;
mod frame;
mod geometry;
mod info;
mod playback;
mod probe;
mod ui;
mod worker;

pub use backend::{
    AudioDecoder, AudioSpec, FfmpegBackend, HardwareDecode, MediaBackend, SeekMode, VideoDecoder,
    default_backend,
};
pub use clock::{Envelope, FramePick, PlaybackClock, pick_frame};
pub use error::{Error, Result, StreamKind};
pub use frame::{AudioChunk, BufferPool, VideoFrame};
pub use geometry::{
    Composition, ObjectFit, RectF, Rotation, compose, decode_size, fit_rect, rotate_quarter,
};
pub use info::{AudioInfo, MediaInfo, VideoInfo};
pub use playback::{
    Playback, PlaybackOptions, PlaybackState, PlayerEvent, SurfaceGeometry, Tick,
};
pub use probe::{Thumbnailer, probe, thumbnail};
pub use ui::{ControlBarStyle, VideoControls, VideoPlayer, VideoSurface, video_controls, video_surface};
