//! Reading a file without playing it: its facts, and a still picture at a
//! chosen time. Neither needs a window or an audio device, so the slide
//! thumbnail cache and file import can call them from any thread.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::backend::{HardwareDecode, MediaBackend, SeekMode, VideoDecoder, default_backend};
use crate::error::{Error, Result};
use crate::frame::{BufferPool, VideoFrame};
use crate::info::MediaInfo;

/// Duration, size, codecs and rotation of a file, from its headers.
pub fn probe(path: impl AsRef<Path>) -> Result<MediaInfo> {
    default_backend().probe(path.as_ref())
}

/// The picture showing at `at`, upright, scaled down to fit within
/// `max_size` when one is given.
pub fn thumbnail(path: impl AsRef<Path>, at: Duration, max_size: Option<(u32, u32)>) -> Result<VideoFrame> {
    let mut thumbnailer = Thumbnailer::open(path)?;
    thumbnailer.set_max_size(max_size);
    thumbnailer.frame_at(at)
}

/// Takes several stills from one file without opening it each time, as a
/// filmstrip or a trim dialog does.
pub struct Thumbnailer {
    info: MediaInfo,
    decoder: Box<dyn VideoDecoder>,
    pool: BufferPool,
}

impl Thumbnailer {
    /// Opens `path` with the default backend.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::open_with(default_backend(), path)
    }

    /// Opens `path` with the given backend.
    pub fn open_with(backend: Arc<dyn MediaBackend>, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let info = backend.probe(path)?;
        // One picture at a time is not worth a hardware device's setup.
        let decoder = backend.open_video(path, HardwareDecode::Off)?;
        Ok(Self { info, decoder, pool: BufferPool::default() })
    }

    /// What the probe found.
    pub fn info(&self) -> &MediaInfo {
        &self.info
    }

    /// Fits later stills within this many pixels, upright.
    pub fn set_max_size(&mut self, max_size: Option<(u32, u32)>) {
        let size = max_size.and_then(|(width, height)| {
            let video = self.info.video.as_ref()?;
            let rect = crate::geometry::fit_rect(
                width as f32,
                height as f32,
                video.display_aspect(),
                crate::geometry::ObjectFit::Contain,
            );
            Some((rect.width.round().max(1.0) as u32, rect.height.round().max(1.0) as u32))
        });
        self.decoder.set_output_size(size);
    }

    /// The picture showing at `at`. Past the end, the last picture.
    pub fn frame_at(&mut self, at: Duration) -> Result<VideoFrame> {
        self.decoder.seek(at, SeekMode::Accurate)?;
        self.decoder
            .next_frame(&mut self.pool)?
            .ok_or_else(|| Error::Decode(format!("no picture at {:.3} s", at.as_secs_f64())))
    }

    /// Hands a still's buffer back for the next one.
    pub fn recycle(&mut self, frame: VideoFrame) {
        self.pool.give(frame.data);
    }
}
