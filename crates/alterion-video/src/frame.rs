//! Decoded pictures and sound, and the pool that keeps their buffers alive.

use std::time::Duration;

/// One decoded picture, converted to the BGRA layout gpui uploads.
pub struct VideoFrame {
    /// When the frame is first shown, measured from the start of the file.
    pub pts: Duration,
    /// How long the frame stays on screen at normal speed.
    pub duration: Duration,
    /// Width of `data` in pixels.
    pub width: u32,
    /// Height of `data` in pixels.
    pub height: u32,
    /// Rows of `width * 4` bytes, blue, green, red, alpha, top row first.
    pub data: Vec<u8>,
    /// Whether the decoder marked this frame as a keyframe.
    pub key: bool,
    /// Width over height of the upright picture this frame shows. Stored
    /// because a frame scaled with `ObjectFit::Fill` no longer has it.
    pub aspect: f64,
    /// Whether rotation and rounded corners are already in the pixels. A
    /// composed frame is painted as is, centred on the box it was made for.
    pub composed: bool,
}

impl VideoFrame {
    /// The frame as a straight RGBA image, for saving a thumbnail as PNG or
    /// handing it to a CPU renderer such as tiny-skia.
    pub fn to_rgba_image(&self) -> image::RgbaImage {
        let mut rgba = self.data.clone();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::RgbaImage::from_raw(self.width, self.height, rgba)
            .unwrap_or_else(|| image::RgbaImage::new(self.width, self.height))
    }

    /// The colour of one pixel as `[b, g, r, a]`, for tests and for hosts
    /// that sample the picture (an eyedropper, say) without copying it.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = ((y * self.width + x) * 4) as usize;
        self.data.get(at..at + 4).map(|bytes| [bytes[0], bytes[1], bytes[2], bytes[3]])
    }
}

/// A run of decoded sound, already converted to the output device's rate and
/// channel count, as interleaved `f32` samples.
pub struct AudioChunk {
    /// When the first sample is heard, measured from the start of the file.
    pub pts: Duration,
    /// Interleaved samples, `channels` per frame.
    pub samples: Vec<f32>,
    /// Samples per frame.
    pub channels: u16,
    /// Seconds of the file that one output frame covers. It is the inverse
    /// of the device rate at normal speed and grows with the playback rate,
    /// because speeding up is done by resampling to fewer frames.
    pub media_per_frame: f64,
}

impl AudioChunk {
    /// How many frames the chunk holds.
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }

    /// The media time just after the last sample.
    pub fn end(&self) -> Duration {
        self.pts + Duration::from_secs_f64(self.frames() as f64 * self.media_per_frame)
    }
}

/// Byte buffers handed back once a frame is done with, so the next frame of
/// the same size is written into memory that is already mapped.
///
/// A 4K frame is 33 MB. Allocating that per frame means a fresh `mmap`, page
/// faults on every page, and an `munmap` when it is freed, sixty times a
/// second. Keeping a few buffers around turns all of that into nothing.
#[derive(Default)]
pub struct BufferPool {
    free: Vec<Vec<u8>>,
}

/// Spare buffers kept. Presented frames are handed to gpui for good, so
/// spares only come from dropped frames and the rotation step's scratch
/// copy; three covers both, and at 4K three is already 100 MB.
const MAX_SPARE: usize = 3;

impl BufferPool {
    /// A buffer of exactly `len` bytes. Its contents are whatever the last
    /// user left there; callers overwrite every byte.
    pub fn take(&mut self, len: usize) -> Vec<u8> {
        let found = self
            .free
            .iter()
            .position(|buffer| buffer.len() == len)
            .or_else(|| self.free.iter().position(|buffer| buffer.capacity() >= len));
        let mut buffer = match found {
            Some(index) => self.free.swap_remove(index),
            None => Vec::with_capacity(len),
        };
        // Only a length change writes anything: a buffer that already has
        // the right length is handed out untouched.
        buffer.resize(len, 0);
        buffer
    }

    /// Returns a buffer for reuse.
    pub fn give(&mut self, buffer: Vec<u8>) {
        if buffer.capacity() == 0 {
            return;
        }
        if self.free.len() >= MAX_SPARE {
            // Drop the smallest, which is the one least likely to fit.
            if let Some((index, _)) =
                self.free.iter().enumerate().min_by_key(|(_, spare)| spare.capacity())
            {
                self.free.swap_remove(index);
            }
        }
        self.free.push(buffer);
    }

    /// Moves every spare buffer from `other` into this pool.
    pub fn absorb(&mut self, other: &mut BufferPool) {
        for buffer in other.free.drain(..) {
            self.give(buffer);
        }
    }

    /// How many spare buffers are held.
    pub fn spare(&self) -> usize {
        self.free.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_returned_buffer_is_reused_without_reallocating() {
        let mut pool = BufferPool::default();
        let first = pool.take(1024);
        let address = first.as_ptr();
        pool.give(first);
        let second = pool.take(1024);
        assert_eq!(second.as_ptr(), address);
        assert_eq!(pool.spare(), 0);
    }

    #[test]
    fn the_pool_does_not_grow_without_bound() {
        let mut pool = BufferPool::default();
        for size in 1..20 {
            pool.give(vec![0; size * 10]);
        }
        assert_eq!(pool.spare(), MAX_SPARE);
    }

    #[test]
    fn pixels_and_rgba_conversion_agree() {
        let frame = VideoFrame {
            pts: Duration::ZERO,
            duration: Duration::from_millis(40),
            width: 2,
            height: 1,
            data: vec![1, 2, 3, 255, 10, 20, 30, 255],
            key: true,
            aspect: 2.0,
            composed: false,
        };
        assert_eq!(frame.pixel(1, 0), Some([10, 20, 30, 255]));
        assert_eq!(frame.pixel(2, 0), None);
        let rgba = frame.to_rgba_image();
        assert_eq!(rgba.get_pixel(1, 0).0, [30, 20, 10, 255]);
    }

    #[test]
    fn chunk_end_follows_the_media_rate() {
        let chunk = AudioChunk {
            pts: Duration::from_secs(1),
            samples: vec![0.0; 48_000 * 2],
            channels: 2,
            media_per_frame: 2.0 / 48_000.0,
        };
        assert_eq!(chunk.frames(), 48_000);
        let end = chunk.end().as_secs_f64();
        assert!((end - 3.0).abs() < 1e-9, "{end}");
    }
}
