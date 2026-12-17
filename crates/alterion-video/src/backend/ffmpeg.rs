//! The FFmpeg backend, through `ffmpeg-the-third` and, where the safe
//! wrapper has no word for something, its raw `ffi` bindings.
//!
//! The raw calls are the ones a player needs and a transcoder does not:
//! dropping unwanted streams at the demuxer, reading the display matrix,
//! attaching a hardware device, and converting straight into a buffer this
//! crate owns so a frame is written once and never copied.

use std::path::Path;
use std::ptr;
use std::sync::Once;
use std::time::Duration;

use ffmpeg_the_third as ff;
use ff::ffi;
use ff::format::context::Input;
use ff::media::Type as MediaType;

use super::{AudioDecoder, AudioSpec, HardwareDecode, MediaBackend, SeekMode, VideoDecoder};
use crate::error::{Error, Result, StreamKind};
use crate::frame::{AudioChunk, BufferPool, VideoFrame};
use crate::geometry::{Rotation, rotate_quarter};
use crate::info::{AudioInfo, MediaInfo, VideoInfo};

/// FFmpeg, linked dynamically. LGPL builds of it decode every codec the
/// Alterion apps need; see the README for shipping notes.
pub struct FfmpegBackend;

fn initialise() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Registration is automatic since FFmpeg 4; the call remains for the
        // network layer. FFmpeg logs to stderr at info level by default,
        // which would print lines per probed file into the host's console,
        // and even at error level a machine without VA-API prints a failed
        // device probe for every player. Every failure that matters comes
        // back as an `Error`, so only fatal messages are let through.
        let _ = ff::init();
        unsafe { ffi::av_log_set_level(ffi::AV_LOG_FATAL) };
    });
}

fn open_error(path: &Path, error: ff::Error) -> Error {
    Error::Open(format!("{}: {error}", path.display()))
}

fn decode_error(error: ff::Error) -> Error {
    Error::Decode(error.to_string())
}

fn is_again(error: &ff::Error) -> bool {
    matches!(error, ff::Error::Other { errno } if *errno == libc::EAGAIN)
}

fn open_input(path: &Path) -> Result<Input> {
    initialise();
    ff::format::input(path).map_err(|error| open_error(path, error))
}

/// The container's start time in seconds. Every timestamp is measured from
/// it, for both streams, so their offset against each other is kept.
fn container_start(input: &Input) -> f64 {
    let start = unsafe { (*input.as_ptr()).start_time };
    if start == ffi::AV_NOPTS_VALUE { 0.0 } else { start as f64 / f64::from(ffi::AV_TIME_BASE) }
}

fn rational(value: ff::Rational) -> Option<f64> {
    (value.denominator() != 0 && value.numerator() != 0)
        .then(|| f64::from(value.numerator()) / f64::from(value.denominator()))
}

/// Reads the display matrix that phones write instead of turning pixels.
fn stream_rotation(stream: &ff::format::stream::Stream) -> Rotation {
    unsafe {
        let parameters = (*stream.as_ptr()).codecpar;
        if parameters.is_null() {
            return Rotation::None;
        }
        let side = ffi::av_packet_side_data_get(
            (*parameters).coded_side_data,
            (*parameters).nb_coded_side_data,
            ffi::AVPacketSideDataType::DISPLAYMATRIX,
        );
        if side.is_null() || (*side).data.is_null() || (*side).size < 36 {
            return Rotation::None;
        }
        let angle = ffi::av_display_rotation_get((*side).data as *const i32);
        // The matrix states an anticlockwise angle; the picture needs the
        // opposite turn to stand up, as the ffmpeg command line does it.
        if angle.is_nan() { Rotation::None } else { Rotation::from_degrees(-angle) }
    }
}

fn video_info(stream: &ff::format::stream::Stream) -> VideoInfo {
    let parameters = stream.parameters();
    let sample_aspect = rational(parameters.sample_aspect_ratio()).unwrap_or(1.0);
    VideoInfo {
        codec: parameters.id().name().to_owned(),
        width: parameters.width(),
        height: parameters.height(),
        sample_aspect: if sample_aspect > 0.0 { sample_aspect } else { 1.0 },
        frame_rate: rational(stream.avg_frame_rate()).or_else(|| rational(stream.rate())),
        rotation: stream_rotation(stream),
    }
}

fn audio_info(stream: &ff::format::stream::Stream) -> AudioInfo {
    let parameters = stream.parameters();
    AudioInfo {
        codec: parameters.id().name().to_owned(),
        sample_rate: parameters.sample_rate(),
        channels: u16::try_from(parameters.ch_layout().channels()).unwrap_or(2),
    }
}

impl MediaBackend for FfmpegBackend {
    fn name(&self) -> &'static str {
        "ffmpeg"
    }

    fn probe(&self, path: &Path) -> Result<MediaInfo> {
        let input = open_input(path)?;
        let duration = match input.duration() {
            d if d > 0 => Some(Duration::from_secs_f64(d as f64 / f64::from(ffi::AV_TIME_BASE))),
            _ => None,
        };
        let video = input.streams().best(MediaType::Video).map(|stream| video_info(&stream));
        let audio = input.streams().best(MediaType::Audio).map(|stream| audio_info(&stream));
        if video.is_none() && audio.is_none() {
            return Err(Error::Open(format!("{}: no audio or video streams", path.display())));
        }
        Ok(MediaInfo { container: input.format().name().to_owned(), duration, video, audio })
    }

    fn open_video(&self, path: &Path, hardware: HardwareDecode) -> Result<Box<dyn VideoDecoder>> {
        Ok(Box::new(FfmpegVideo::open(path, hardware)?))
    }

    fn open_audio(&self, path: &Path, spec: AudioSpec) -> Result<Box<dyn AudioDecoder>> {
        Ok(Box::new(FfmpegAudio::open(path, spec)?))
    }
}

/// Tells the demuxer to skip every stream but one, so the picture reader
/// never parses sound packets and the other way round.
fn discard_all_but(input: &mut Input, keep: usize) {
    unsafe {
        let context = input.as_mut_ptr();
        for index in 0..(*context).nb_streams as usize {
            if index != keep {
                (**(*context).streams.add(index)).discard = ffi::AVDiscard::ALL;
            }
        }
    }
}

/// Seeks the container to the keyframe at or before `target`, falling back
/// to any keyframe when there is none before it (a file whose first
/// timestamp is slightly after zero, say).
fn seek_input(input: &mut Input, start: f64, target: Duration) -> Result<()> {
    let ts = ((target.as_secs_f64() + start) * f64::from(ffi::AV_TIME_BASE)) as i64;
    input.seek(ts, ..=ts).or_else(|_| input.seek(ts, ..)).map_err(decode_error)
}

/// What one decoded frame's timestamp means in seconds of media.
struct Timing {
    time_base: f64,
    start: f64,
    fallback_duration: f64,
}

impl Timing {
    fn pts(&self, frame: &ff::Frame, previous_end: f64) -> f64 {
        match frame.timestamp().or(frame.pts()) {
            Some(pts) => pts as f64 * self.time_base - self.start,
            None => previous_end,
        }
    }

    fn duration(&self, frame: &ff::Frame) -> f64 {
        let stated = unsafe { (*frame.as_ptr()).duration };
        if stated > 0 { stated as f64 * self.time_base } else { self.fallback_duration }
    }
}

/// The hardware device for this platform, as FFmpeg names it.
fn platform_device() -> ffi::AVHWDeviceType {
    if cfg!(target_os = "windows") {
        ffi::AVHWDeviceType::D3D11VA
    } else if cfg!(target_os = "macos") {
        ffi::AVHWDeviceType::VIDEOTOOLBOX
    } else {
        ffi::AVHWDeviceType::VAAPI
    }
}

/// A reference to a hardware device context, released on drop.
struct HardwareDevice(*mut ffi::AVBufferRef);

// The device context is reference counted and thread safe in FFmpeg; the
// pointer is only touched by the thread that owns the decoder.
unsafe impl Send for HardwareDevice {}

impl HardwareDevice {
    fn create() -> Option<Self> {
        let mut device = ptr::null_mut();
        let status = unsafe {
            ffi::av_hwdevice_ctx_create(&mut device, platform_device(), ptr::null(), ptr::null_mut(), 0)
        };
        (status >= 0 && !device.is_null()).then_some(Self(device))
    }
}

impl Drop for HardwareDevice {
    fn drop(&mut self) {
        unsafe { ffi::av_buffer_unref(&mut self.0) };
    }
}

/// A scaler cached for one input and output shape.
struct Scaler {
    key: (ffi::AVPixelFormat, u32, u32, u32, u32),
    context: ff::software::scaling::Context,
}

// An sws context has no thread affinity; it must only not be used from two
// threads at once. It is owned by one decoder, which is owned by one worker
// thread at a time, so moving it with the decoder is sound.
unsafe impl Send for Scaler {}

/// FFmpeg's colour matrix for a frame's colour space. Without this, sws
/// assumes BT.601 and HD video comes out with a green cast in its reds.
fn colour_matrix(space: ffi::AVColorSpace) -> i32 {
    match space {
        ffi::AVColorSpace::BT709 => ffi::SWS_CS_ITU709,
        ffi::AVColorSpace::BT2020_NCL | ffi::AVColorSpace::BT2020_CL => ffi::SWS_CS_BT2020,
        ffi::AVColorSpace::SMPTE240M => ffi::SWS_CS_SMPTE240M,
        ffi::AVColorSpace::FCC => ffi::SWS_CS_FCC,
        _ => ffi::SWS_CS_DEFAULT,
    }
}

struct FfmpegVideo {
    path: std::path::PathBuf,
    input: Input,
    stream: usize,
    decoder: ff::decoder::Video,
    timing: Timing,
    rotation: Rotation,
    aspect: f64,
    native: (u32, u32),
    hardware: Option<HardwareDevice>,
    produced_any: bool,
    raw: ff::frame::Video,
    transferred: ff::frame::Video,
    /// The last frame skipped during an accurate seek, kept so a target
    /// past the final frame still lands on something.
    skipped: ff::frame::Video,
    have_skipped: bool,
    skip_until: Option<f64>,
    previous_end: f64,
    eof_sent: bool,
    output: Option<(u32, u32)>,
    scaler: Option<Scaler>,
}

impl FfmpegVideo {
    fn open(path: &Path, hardware: HardwareDecode) -> Result<Self> {
        let mut input = open_input(path)?;
        let stream = input
            .streams()
            .best(MediaType::Video)
            .ok_or(Error::NoStream(StreamKind::Video))?;
        let index = stream.index();
        let info = video_info(&stream);
        let timing = Timing {
            time_base: rational(stream.time_base()).unwrap_or(1.0 / 90_000.0),
            start: container_start(&input),
            fallback_duration: info.frame_duration().as_secs_f64(),
        };
        let mut context = ff::codec::context::Context::from_parameters(stream.parameters())
            .map_err(decode_error)?;
        discard_all_but(&mut input, index);

        // Frame threads decode several frames at once, which is what keeps
        // 4K60 software decode ahead of the display. Zero means one thread
        // per core, chosen by FFmpeg.
        context.set_threading(ff::codec::threading::Config::kind(ff::codec::threading::Type::Frame));
        let device = match hardware {
            HardwareDecode::Auto => HardwareDevice::create(),
            HardwareDecode::Off => None,
        };
        if let Some(device) = &device {
            unsafe { (*context.as_mut_ptr()).hw_device_ctx = ffi::av_buffer_ref(device.0) };
        }
        let decoder = context
            .decoder()
            .video()
            .map_err(|_| Error::UnsupportedCodec(info.codec.clone()))?;
        let (display_width, display_height) = info.display_size();
        Ok(Self {
            path: path.to_owned(),
            input,
            stream: index,
            decoder,
            timing,
            rotation: info.rotation,
            aspect: info.display_aspect(),
            native: (display_width, display_height),
            hardware: device,
            produced_any: false,
            raw: ff::frame::Video::empty(),
            transferred: ff::frame::Video::empty(),
            skipped: ff::frame::Video::empty(),
            have_skipped: false,
            skip_until: None,
            previous_end: 0.0,
            eof_sent: false,
            output: None,
            scaler: None,
        })
    }

    /// Feeds the decoder one packet of this stream, or the end of stream.
    /// Returns false once there is nothing more to feed.
    fn feed(&mut self) -> Result<bool> {
        if self.eof_sent {
            return Ok(false);
        }
        loop {
            let mut packet = ff::Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() == self.stream => {
                    return match self.decoder.send_packet(&packet) {
                        // A damaged packet costs one picture, not playback.
                        Ok(()) | Err(ff::Error::InvalidData) => Ok(true),
                        Err(error) => Err(decode_error(error)),
                    };
                }
                Ok(()) => continue,
                Err(ff::Error::Eof) => {
                    self.eof_sent = true;
                    self.decoder.send_eof().map_err(decode_error)?;
                    return Ok(true);
                }
                Err(error) => return Err(decode_error(error)),
            }
        }
    }

    /// When the hardware path fails before producing a single frame (the
    /// driver claims the codec but not this profile, say), start again on
    /// the CPU from the same place.
    fn fall_back_to_software(&mut self) -> Result<()> {
        let resume = Duration::from_secs_f64(self.previous_end.max(0.0));
        let mut software = Self::open(&self.path, HardwareDecode::Off)?;
        software.output = self.output;
        software.seek(resume, SeekMode::Accurate)?;
        *self = software;
        Ok(())
    }

    /// The size frames are converted to: the requested size in upright
    /// terms, turned back to stored terms, never larger than the picture.
    fn target_size(&self) -> (u32, u32) {
        let upright = match self.output {
            Some(size) => crate::geometry::decode_size(
                (size.0 as f32, size.1 as f32),
                self.native,
            ),
            None => self.native,
        };
        if self.rotation.swaps_axes() { (upright.1, upright.0) } else { upright }
    }

    fn convert(&mut self, use_skipped: bool, pool: &mut BufferPool) -> Result<VideoFrame> {
        let source = if use_skipped { &self.skipped } else { &self.raw };
        let pts = self.timing.pts(source, self.previous_end);
        let duration = self.timing.duration(source);
        let key = unsafe { (*source.as_ptr()).flags } & ffi::AV_FRAME_FLAG_KEY != 0;
        // A hardware frame lives in video memory; bring it down first.
        let in_video_memory = unsafe { !(*source.as_ptr()).hw_frames_ctx.is_null() };
        let hardware_format = self.hardware.is_some() && in_video_memory;
        let source = if hardware_format {
            let status = unsafe {
                ffi::av_frame_unref(self.transferred.as_mut_ptr());
                ffi::av_hwframe_transfer_data(self.transferred.as_mut_ptr(), source.as_ptr(), 0)
            };
            if status < 0 {
                return Err(decode_error(ff::Error::from(status)));
            }
            &self.transferred
        } else {
            source
        };

        let (width, height) = self.target_size();
        let format: ffi::AVPixelFormat = unsafe { ffi::AVPixelFormat((*source.as_ptr()).format) };
        let key_shape = (format, source.width(), source.height(), width, height);
        if self.scaler.as_ref().is_none_or(|scaler| scaler.key != key_shape) {
            let mut context = ff::software::scaling::Context::get(
                source.format(),
                source.width(),
                source.height(),
                ff::format::Pixel::BGRA,
                width,
                height,
                ff::software::scaling::Flags::BILINEAR,
            )
            .map_err(decode_error)?;
            unsafe {
                let space = (*source.as_ptr()).colorspace;
                let full_range = (*source.as_ptr()).color_range == ffi::AVColorRange::JPEG;
                let output_table = ffi::sws_getCoefficients(ffi::SWS_CS_DEFAULT);
                ffi::sws_setColorspaceDetails(
                    context.as_mut_ptr(),
                    ffi::sws_getCoefficients(colour_matrix(space)),
                    i32::from(full_range),
                    output_table,
                    1,
                    0,
                    1 << 16,
                    1 << 16,
                );
            }
            self.scaler = Some(Scaler { key: key_shape, context });
        }
        let scaler = self.scaler.as_mut().expect("scaler was just made");

        let stride = width as usize * 4;
        let mut data = pool.take(stride * height as usize);
        let destination = [data.as_mut_ptr(), ptr::null_mut(), ptr::null_mut(), ptr::null_mut()];
        let strides = [stride as i32, 0, 0, 0];
        let rows = unsafe {
            ffi::sws_scale(
                scaler.context.as_mut_ptr(),
                (*source.as_ptr()).data.as_ptr() as *const *const u8,
                (*source.as_ptr()).linesize.as_ptr(),
                0,
                source.height() as i32,
                destination.as_ptr(),
                strides.as_ptr(),
            )
        };
        if rows <= 0 {
            pool.give(data);
            return Err(Error::Decode("the frame could not be converted".to_owned()));
        }

        let (data, width, height) = if self.rotation == Rotation::None {
            (data, width, height)
        } else {
            let mut turned = pool.take(data.len());
            let (w, h) = rotate_quarter(&data, width, height, self.rotation, &mut turned);
            pool.give(data);
            (turned, w, h)
        };

        self.previous_end = pts + duration;
        self.produced_any = true;
        Ok(VideoFrame {
            pts: Duration::from_secs_f64(pts.max(0.0)),
            duration: Duration::from_secs_f64(duration),
            width,
            height,
            data,
            key,
            aspect: self.aspect,
            composed: false,
        })
    }
}

impl VideoDecoder for FfmpegVideo {
    fn set_output_size(&mut self, size: Option<(u32, u32)>) {
        self.output = size;
    }

    fn seek(&mut self, target: Duration, mode: SeekMode) -> Result<()> {
        seek_input(&mut self.input, self.timing.start, target)?;
        self.decoder.flush();
        self.eof_sent = false;
        self.have_skipped = false;
        self.previous_end = target.as_secs_f64();
        self.skip_until = match mode {
            SeekMode::Accurate => Some(target.as_secs_f64()),
            SeekMode::Keyframe => None,
        };
        Ok(())
    }

    fn next_frame(&mut self, pool: &mut BufferPool) -> Result<Option<VideoFrame>> {
        loop {
            match self.decoder.receive_frame(&mut self.raw) {
                Ok(()) => {
                    if let Some(target) = self.skip_until {
                        let pts = self.timing.pts(&self.raw, self.previous_end);
                        let end = pts + self.timing.duration(&self.raw);
                        // Half a millisecond of slack absorbs timestamps that
                        // were rounded to the container's time base.
                        if end <= target + 0.0005 {
                            self.previous_end = end;
                            std::mem::swap(&mut self.raw, &mut self.skipped);
                            self.have_skipped = true;
                            continue;
                        }
                        self.skip_until = None;
                    }
                    return self.convert(false, pool).map(Some);
                }
                Err(ff::Error::Eof) => {
                    if self.skip_until.take().is_some() && self.have_skipped {
                        self.have_skipped = false;
                        return self.convert(true, pool).map(Some);
                    }
                    return Ok(None);
                }
                Err(error) if is_again(&error) => {
                    let fed = self.feed();
                    match fed {
                        Ok(true) => {}
                        Ok(false) => return Ok(None),
                        Err(_) if self.hardware.is_some() && !self.produced_any => {
                            self.fall_back_to_software()?;
                        }
                        Err(error) => return Err(error),
                    }
                }
                Err(_) if self.hardware.is_some() && !self.produced_any => {
                    self.fall_back_to_software()?;
                }
                Err(error) => return Err(decode_error(error)),
            }
        }
    }

    fn is_hardware(&self) -> bool {
        self.hardware.is_some()
    }
}

struct Resampler {
    key: (i32, u32, u32),
    context: ff::software::resampling::Context,
}

struct FfmpegAudio {
    input: Input,
    stream: usize,
    decoder: ff::decoder::Audio,
    timing: Timing,
    spec: AudioSpec,
    raw: ff::frame::Audio,
    resampler: Option<Resampler>,
    skip_until: Option<f64>,
    previous_end: f64,
    eof_sent: bool,
}

impl FfmpegAudio {
    fn open(path: &Path, spec: AudioSpec) -> Result<Self> {
        let mut input = open_input(path)?;
        let stream = input
            .streams()
            .best(MediaType::Audio)
            .ok_or(Error::NoStream(StreamKind::Audio))?;
        let index = stream.index();
        let codec = stream.parameters().id().name().to_owned();
        let timing = Timing {
            time_base: rational(stream.time_base()).unwrap_or(1.0 / 48_000.0),
            start: container_start(&input),
            fallback_duration: 0.0,
        };
        let context = ff::codec::context::Context::from_parameters(stream.parameters())
            .map_err(decode_error)?;
        discard_all_but(&mut input, index);
        let decoder = context.decoder().audio().map_err(|_| Error::UnsupportedCodec(codec))?;
        Ok(Self {
            input,
            stream: index,
            decoder,
            timing,
            spec,
            raw: ff::frame::Audio::empty(),
            resampler: None,
            skip_until: None,
            previous_end: 0.0,
            eof_sent: false,
        })
    }

    /// Output frames per second of media: fewer at a higher speed.
    fn output_rate(&self) -> u32 {
        let speed = self.spec.speed.clamp(0.25, 4.0);
        (f64::from(self.spec.sample_rate) / speed).round().max(1000.0) as u32
    }

    fn feed(&mut self) -> Result<bool> {
        if self.eof_sent {
            return Ok(false);
        }
        loop {
            let mut packet = ff::Packet::empty();
            match packet.read(&mut self.input) {
                Ok(()) if packet.stream() == self.stream => {
                    return match self.decoder.send_packet(&packet) {
                        Ok(()) | Err(ff::Error::InvalidData) => Ok(true),
                        Err(error) => Err(decode_error(error)),
                    };
                }
                Ok(()) => continue,
                Err(ff::Error::Eof) => {
                    self.eof_sent = true;
                    self.decoder.send_eof().map_err(decode_error)?;
                    return Ok(true);
                }
                Err(error) => return Err(decode_error(error)),
            }
        }
    }

    fn resampler(&mut self) -> Result<&mut Resampler> {
        let rate = self.output_rate();
        let key = (
            unsafe { (*self.raw.as_ptr()).format },
            self.raw.ch_layout().channels(),
            self.raw.rate(),
        );
        if self.resampler.as_ref().is_none_or(|resampler| resampler.key != key) {
            let context = ff::software::resampling::Context::get2(
                self.raw.format(),
                self.raw.ch_layout(),
                self.raw.rate(),
                ff::format::Sample::F32(ff::format::sample::Type::Packed),
                ff::ChannelLayout::default_for_channels(u32::from(self.spec.channels)),
                rate,
            )
            .map_err(decode_error)?;
            self.resampler = Some(Resampler { key, context });
        }
        Ok(self.resampler.as_mut().expect("resampler was just made"))
    }

    fn convert(&mut self, mut buffer: Vec<f32>) -> Result<Option<AudioChunk>> {
        let pts = self.timing.pts(&self.raw, self.previous_end);
        let input_frames = self.raw.samples();
        let input_rate = f64::from(self.raw.rate().max(1));
        self.previous_end = pts + input_frames as f64 / input_rate;
        let channels = usize::from(self.spec.channels.max(1));
        // Resampled to `output_rate` frames per media second and played at
        // the device rate, each frame stands for this much of the file.
        let media_per_frame = 1.0 / f64::from(self.output_rate());
        let extended = unsafe { (*self.raw.as_ptr()).extended_data } as *const *const u8;
        let resampler = self.resampler()?;
        let capacity = unsafe {
            ffi::swr_get_out_samples(resampler.context.as_mut_ptr(), input_frames as i32)
        }
        .max(0) as usize;
        buffer.clear();
        buffer.resize(capacity * channels, 0.0);
        let mut output = buffer.as_mut_ptr() as *mut u8;
        let written = unsafe {
            ffi::swr_convert(
                resampler.context.as_mut_ptr(),
                &mut output as *mut *mut u8 as *const *mut u8,
                capacity as i32,
                extended,
                input_frames as i32,
            )
        };
        if written < 0 {
            return Err(decode_error(ff::Error::from(written)));
        }
        buffer.truncate(written as usize * channels);

        let mut start = pts;
        if let Some(target) = self.skip_until {
            let drop_frames = ((target - pts) / media_per_frame).ceil();
            if drop_frames > 0.0 {
                let drop_samples = (drop_frames as usize * channels).min(buffer.len());
                buffer.drain(..drop_samples);
                start += drop_frames * media_per_frame;
            }
            if buffer.is_empty() {
                return Ok(None);
            }
            self.skip_until = None;
        }
        Ok(Some(AudioChunk {
            pts: Duration::from_secs_f64(start.max(0.0)),
            samples: buffer,
            channels: self.spec.channels,
            media_per_frame,
        }))
    }
}

impl AudioDecoder for FfmpegAudio {
    fn seek(&mut self, target: Duration) -> Result<()> {
        seek_input(&mut self.input, self.timing.start, target)?;
        self.decoder.flush();
        // The resampler holds a few samples of the old position.
        self.resampler = None;
        self.eof_sent = false;
        self.previous_end = target.as_secs_f64();
        self.skip_until = Some(target.as_secs_f64());
        Ok(())
    }

    fn set_speed(&mut self, speed: f64) -> Result<()> {
        self.spec.speed = speed;
        self.resampler = None;
        Ok(())
    }

    fn next_chunk(&mut self, mut buffer: Vec<f32>) -> Result<Option<AudioChunk>> {
        loop {
            match self.decoder.receive_frame(&mut self.raw) {
                Ok(()) => {
                    // A chunk wholly before an accurate seek's target comes
                    // back empty; keep decoding.
                    match self.convert(std::mem::take(&mut buffer))? {
                        Some(chunk) => return Ok(Some(chunk)),
                        None => continue,
                    }
                }
                Err(ff::Error::Eof) => return Ok(None),
                Err(error) if is_again(&error) => {
                    if !self.feed()? {
                        return Ok(None);
                    }
                }
                Err(error) => return Err(decode_error(error)),
            }
        }
    }
}
