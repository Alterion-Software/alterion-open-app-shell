//! What a probe learns about a file without decoding it.

use std::time::Duration;

use crate::geometry::Rotation;

/// Everything the probe API reports about a media file.
#[derive(Debug, Clone, PartialEq)]
pub struct MediaInfo {
    /// The container's short name as the backend reports it, such as
    /// `mov,mp4,m4a,3gp,3g2,mj2` or `matroska,webm`.
    pub container: String,
    /// The playable length, when the container states one.
    pub duration: Option<Duration>,
    /// The picture stream that playback would use, if there is one.
    pub video: Option<VideoInfo>,
    /// The sound stream that playback would use, if there is one.
    pub audio: Option<AudioInfo>,
}

/// The picture stream of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoInfo {
    /// The codec's short name, such as `h264`, `hevc`, `vp9` or `av1`.
    pub codec: String,
    /// The stored width in pixels, before the sample aspect ratio and the
    /// rotation are applied.
    pub width: u32,
    /// The stored height in pixels.
    pub height: u32,
    /// The shape of one stored pixel, width over height. Anamorphic files
    /// store narrow pixels and say so here; nearly everything else is 1.
    pub sample_aspect: f64,
    /// The average frame rate, when the container knows it.
    pub frame_rate: Option<f64>,
    /// How far the stored picture must turn, clockwise, to stand upright.
    /// Phones write this instead of turning the pixels.
    pub rotation: Rotation,
}

impl VideoInfo {
    /// The picture's size as it should be shown: square pixels, upright.
    pub fn display_size(&self) -> (u32, u32) {
        let width = (f64::from(self.width) * self.sample_aspect).round().max(1.0) as u32;
        if self.rotation.swaps_axes() {
            (self.height, width)
        } else {
            (width, self.height)
        }
    }

    /// Width over height of the upright picture.
    pub fn display_aspect(&self) -> f64 {
        let (width, height) = self.display_size();
        f64::from(width) / f64::from(height.max(1))
    }

    /// How long one frame is shown at the average rate. Frame stepping
    /// uses this to know how far back the previous frame is.
    pub fn frame_duration(&self) -> Duration {
        match self.frame_rate {
            Some(rate) if rate > 0.0 => Duration::from_secs_f64(1.0 / rate),
            // A rate the container would not state is most often 30.
            _ => Duration::from_secs_f64(1.0 / 30.0),
        }
    }
}

/// The sound stream of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    /// The codec's short name, such as `aac`, `opus` or `mp3`.
    pub codec: String,
    /// Samples per second per channel.
    pub sample_rate: u32,
    /// The number of channels.
    pub channels: u16,
}
