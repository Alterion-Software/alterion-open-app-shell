//! The seam between playback and whatever decodes the file.
//!
//! The player opens the file twice, once for pictures and once for sound,
//! and drives each from its own thread. Two independent readers cost a
//! second file handle and a little demuxing, and in return neither stream
//! can stall the other: a full picture queue never blocks sound from being
//! read, which is the classic way a single-demuxer player deadlocks when
//! the audio clock waits for video that waits for space.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::error::Result;
use crate::frame::{AudioChunk, BufferPool, VideoFrame};
use crate::info::MediaInfo;

mod ffmpeg;

pub use ffmpeg::FfmpegBackend;

/// How exactly a seek lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeekMode {
    /// On the frame that is showing at the target time. Decodes from the
    /// keyframe before the target and discards up to it, so it costs up to
    /// a whole group of pictures.
    Accurate,
    /// On the keyframe at or before the target. Immediate, and what a
    /// scrubber uses while it is being dragged.
    Keyframe,
}

/// Whether to ask the platform's video decoder (VA-API, D3D11VA,
/// VideoToolbox) to do the work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HardwareDecode {
    /// Decode on the CPU. Thumbnails use this: one frame is not worth the
    /// cost of setting up a device.
    #[default]
    Off,
    /// Use the platform decoder when it exists and takes the codec, and
    /// fall back to the CPU quietly when it does not.
    Auto,
}

/// The format the audio decoder hands sound back in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioSpec {
    /// The output device's sample rate.
    pub sample_rate: u32,
    /// The output device's channel count.
    pub channels: u16,
    /// The playback rate. Sound is resampled to fewer or more frames, so it
    /// plays faster or slower at a higher or lower pitch.
    pub speed: f64,
}

/// A media library that can read files.
pub trait MediaBackend: Send + Sync {
    /// A short name for logs and the README's comparison.
    fn name(&self) -> &'static str;

    /// Reads the file's headers: duration, streams, codecs, rotation.
    fn probe(&self, path: &Path) -> Result<MediaInfo>;

    /// Opens the file's best picture stream for decoding.
    fn open_video(&self, path: &Path, hardware: HardwareDecode) -> Result<Box<dyn VideoDecoder>>;

    /// Opens the file's best sound stream for decoding to `spec`.
    fn open_audio(&self, path: &Path, spec: AudioSpec) -> Result<Box<dyn AudioDecoder>>;
}

/// Decodes one picture stream, in order, from wherever it last sought to.
pub trait VideoDecoder: Send {
    /// The largest size, upright and in pixels, the frames are wanted at.
    /// `None` means the picture's own size. Frames are never scaled up.
    fn set_output_size(&mut self, size: Option<(u32, u32)>);

    /// Moves to `target`. The next frame returned is the one showing at the
    /// target for [`SeekMode::Accurate`], or the keyframe before it.
    fn seek(&mut self, target: Duration, mode: SeekMode) -> Result<()>;

    /// The next frame, or `None` at the end of the stream. Pixel buffers
    /// are taken from `pool`.
    fn next_frame(&mut self, pool: &mut BufferPool) -> Result<Option<VideoFrame>>;

    /// Whether frames are coming from a hardware decoder.
    fn is_hardware(&self) -> bool;
}

/// Decodes one sound stream to the device's format.
pub trait AudioDecoder: Send {
    /// Moves to `target`; the next chunk starts exactly there.
    fn seek(&mut self, target: Duration) -> Result<()>;

    /// Changes the playback rate for the chunks decoded from here on.
    fn set_speed(&mut self, speed: f64) -> Result<()>;

    /// The next run of sound, or `None` at the end. `buffer` is a spent
    /// chunk's storage to fill, so steady playback allocates nothing.
    fn next_chunk(&mut self, buffer: Vec<f32>) -> Result<Option<AudioChunk>>;
}

/// The backend used when none is named: FFmpeg. See the README for why.
pub fn default_backend() -> Arc<dyn MediaBackend> {
    Arc::new(FfmpegBackend)
}
