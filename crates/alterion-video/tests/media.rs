//! Tests against real files, made at test time with the ffmpeg command line
//! so the repository carries no binary media. Every test skips, with a
//! message, when the ffmpeg CLI is not installed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use alterion_video::{
    AudioSpec, Error, HardwareDecode, Playback, PlaybackOptions, PlaybackState,
    PlayerEvent, Rotation, SeekMode, Thumbnailer, VideoFrame, default_backend, probe, thumbnail,
};

struct Clips {
    h264_aac: PathBuf,
    vp9_opus: PathBuf,
    av1_mp3: PathBuf,
    hevc: PathBuf,
    rotated: PathBuf,
    /// 64 by 64, 25 fps, 4 s, lossless: frame N is a flat grey of luma
    /// 16 + 2N, so any decoded picture says which frame it is.
    counter: PathBuf,
}

fn ffmpeg(args: &[&str]) -> bool {
    Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(args)
        .output()
        .is_ok_and(|output| output.status.success())
}

fn path_arg(path: &Path) -> &str {
    path.to_str().expect("the cargo temp dir is valid UTF-8")
}

const TEST_SOURCE: &str = "testsrc2=size=320x240:rate=25:duration=3";
const TONE: &str = "sine=frequency=440:duration=3";

fn make_clips() -> Option<Clips> {
    if !ffmpeg(&["-version"]) {
        return None;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("alterion-video-clips");
    std::fs::create_dir_all(&dir).ok()?;
    let clips = Clips {
        h264_aac: dir.join("h264_aac.mp4"),
        vp9_opus: dir.join("vp9_opus.webm"),
        av1_mp3: dir.join("av1_mp3.mkv"),
        hevc: dir.join("hevc.mov"),
        rotated: dir.join("rotated.mp4"),
        counter: dir.join("counter.mp4"),
    };
    let with_tone = |video: &[&str], audio: &[&str], out: &Path| {
        let mut args = vec!["-f", "lavfi", "-i", TEST_SOURCE, "-f", "lavfi", "-i", TONE];
        args.extend_from_slice(video);
        args.extend_from_slice(audio);
        args.extend_from_slice(&["-shortest", path_arg(out)]);
        ffmpeg(&args)
    };
    let made = with_tone(
        &["-c:v", "libx264", "-preset", "ultrafast", "-g", "25", "-pix_fmt", "yuv420p"],
        &["-c:a", "aac"],
        &clips.h264_aac,
    ) && with_tone(
        &["-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-g", "25"],
        &["-c:a", "libopus"],
        &clips.vp9_opus,
    ) && with_tone(
        &["-c:v", "libsvtav1", "-preset", "12", "-g", "25"],
        &["-c:a", "libmp3lame"],
        &clips.av1_mp3,
    ) && ffmpeg(&[
        "-f", "lavfi", "-i", TEST_SOURCE, "-c:v", "libx265", "-preset", "ultrafast",
        "-x265-params", "log-level=error", "-g", "25", "-tag:v", "hvc1", path_arg(&clips.hevc),
    ]) && ffmpeg(&[
        "-display_rotation", "90", "-i", path_arg(&clips.h264_aac), "-c", "copy",
        path_arg(&clips.rotated),
    ]) && ffmpeg(&[
        "-f", "lavfi", "-i",
        "color=c=gray:s=64x64:r=25:d=4,format=yuv420p,geq=lum='16+2*N':cb=128:cr=128",
        "-c:v", "libx264", "-qp", "0", "-g", "25", "-bf", "2", path_arg(&clips.counter),
    ]);
    made.then_some(clips)
}

fn clips() -> Option<&'static Clips> {
    static CLIPS: OnceLock<Option<Clips>> = OnceLock::new();
    CLIPS
        .get_or_init(|| {
            let clips = make_clips();
            if clips.is_none() {
                // Written to the stream directly rather than with eprintln,
                // which the test harness captures and hides for passing
                // tests, so the skip is seen once per run.
                let _ = std::io::stderr().write_all(
                    b"skipping media tests: the ffmpeg command line (with x264, x265, vpx, \
                      svt-av1, opus and lame) is needed to make the test clips\n",
                );
            }
            clips
        })
        .as_ref()
}

/// Which frame of the counter clip a decoded picture is.
fn counter_index(frame: &VideoFrame) -> u32 {
    let [_, _, red, _] = frame.pixel(frame.width / 2, frame.height / 2).expect("centre pixel");
    // Limited range luma 16 + 2N becomes full range 2N * 255 / 219.
    (f64::from(red) / (2.0 * 255.0 / 219.0)).round() as u32
}

fn secs(value: f64) -> Duration {
    Duration::from_secs_f64(value)
}

#[test]
fn probe_reports_codecs_containers_sizes_and_durations() {
    let Some(clips) = clips() else { return };
    let cases = [
        (&clips.h264_aac, "h264", Some("aac"), "mp4"),
        (&clips.vp9_opus, "vp9", Some("opus"), "webm"),
        (&clips.av1_mp3, "av1", Some("mp3"), "matroska"),
        (&clips.hevc, "hevc", None, "mov"),
    ];
    for (path, video_codec, audio_codec, container) in cases {
        let info = probe(path).expect("probe");
        let video = info.video.as_ref().expect("a video stream");
        assert_eq!(video.codec, video_codec, "{}", path.display());
        assert_eq!((video.width, video.height), (320, 240));
        assert_eq!(video.display_size(), (320, 240));
        assert_eq!(video.rotation, Rotation::None);
        assert!((video.frame_rate.expect("a frame rate") - 25.0).abs() < 0.01);
        assert_eq!(info.audio.as_ref().map(|audio| audio.codec.as_str()), audio_codec);
        assert!(info.container.contains(container), "{} is {}", path.display(), info.container);
        let duration = info.duration.expect("a duration").as_secs_f64();
        assert!((duration - 3.0).abs() < 0.15, "{} lasts {duration}", path.display());
    }
    let audio = probe(&clips.h264_aac).expect("probe").audio.expect("audio");
    assert_eq!(audio.channels, 1);
    assert_eq!(audio.sample_rate, 44_100);
}

#[test]
fn probe_reads_the_display_matrix() {
    let Some(clips) = clips() else { return };
    let video = probe(&clips.rotated).expect("probe").video.expect("video");
    // ffmpeg's -display_rotation 90 is anticlockwise, so the picture needs
    // a quarter turn anticlockwise (three clockwise) to stand up.
    assert_eq!(video.rotation, Rotation::Cw270);
    assert_eq!(video.display_size(), (240, 320));
    let frame = thumbnail(&clips.rotated, secs(1.0), None).expect("thumbnail");
    assert_eq!((frame.width, frame.height), (240, 320));
}

#[test]
fn probing_bad_input_fails_cleanly() {
    let missing = probe("/nonexistent/clip.mp4");
    assert!(matches!(missing, Err(Error::Open(_))), "{missing:?}");
    let not_media = std::env::temp_dir().join("alterion-video-not-media.txt");
    std::fs::write(&not_media, "plain text, not a video").expect("write");
    assert!(probe(&not_media).is_err());
    std::fs::remove_file(&not_media).ok();
}

#[test]
fn thumbnails_land_on_the_frame_at_the_timestamp() {
    let Some(clips) = clips() else { return };
    for (time, expected) in [(0.0, 0), (1.5, 37), (2.02, 50), (3.99, 99)] {
        let frame = thumbnail(&clips.counter, secs(time), None).expect("thumbnail");
        assert_eq!((frame.width, frame.height), (64, 64));
        assert_eq!(counter_index(&frame), expected, "at {time} s");
        assert!(frame.pts <= secs(time) && secs(time) < frame.pts + frame.duration + secs(0.001));
    }
    // Past the end, the last picture rather than an error.
    let last = thumbnail(&clips.counter, secs(30.0), None).expect("thumbnail past the end");
    assert_eq!(counter_index(&last), 99);
}

#[test]
fn thumbnails_scale_down_to_fit_and_never_up() {
    let Some(clips) = clips() else { return };
    let small = thumbnail(&clips.h264_aac, secs(1.0), Some((160, 160))).expect("thumbnail");
    assert_eq!((small.width, small.height), (160, 120));
    let big = thumbnail(&clips.h264_aac, secs(1.0), Some((1920, 1080))).expect("thumbnail");
    assert_eq!((big.width, big.height), (320, 240));
    assert!(big.data.iter().any(|byte| *byte != 0));
}

#[test]
fn every_codec_decodes_a_picture() {
    let Some(clips) = clips() else { return };
    for path in [&clips.h264_aac, &clips.vp9_opus, &clips.av1_mp3, &clips.hevc] {
        let mut thumbnailer = Thumbnailer::open(path).expect("open");
        for time in [0.0, 1.3, 2.9] {
            let frame = thumbnailer.frame_at(secs(time)).expect("frame");
            assert_eq!((frame.width, frame.height), (320, 240), "{}", path.display());
            // testsrc2 is colourful; an all-black frame means a failed convert.
            assert!(frame.data.chunks(4).any(|pixel| pixel[0] > 40 || pixel[1] > 40 || pixel[2] > 40));
            thumbnailer.recycle(frame);
        }
    }
}

#[test]
fn accurate_and_keyframe_seeks_land_where_they_say() {
    let Some(clips) = clips() else { return };
    let backend = default_backend();
    let mut decoder = backend.open_video(&clips.counter, HardwareDecode::Off).expect("open");
    let mut pool = alterion_video::BufferPool::default();
    for (time, expected) in [(2.5, 62), (0.52, 13), (3.0, 75), (1.0, 25), (1.03, 25)] {
        decoder.seek(secs(time), SeekMode::Accurate).expect("seek");
        let frame = decoder.next_frame(&mut pool).expect("decode").expect("a frame");
        assert_eq!(counter_index(&frame), expected, "accurate seek to {time}");
        // The following frames follow on in order.
        let next = decoder.next_frame(&mut pool).expect("decode").expect("a frame");
        assert_eq!(counter_index(&next), expected + 1);
        pool.give(frame.data);
        pool.give(next.data);
    }
    // With a keyframe every 25 frames, a keyframe seek lands on a whole second.
    for (time, keyframe) in [(2.5, 50), (0.9, 0), (3.2, 75)] {
        decoder.seek(secs(time), SeekMode::Keyframe).expect("seek");
        let frame = decoder.next_frame(&mut pool).expect("decode").expect("a frame");
        assert!(frame.key, "keyframe seek to {time} landed on a non-key frame");
        assert_eq!(counter_index(&frame), keyframe, "keyframe seek to {time}");
        assert!(frame.pts <= secs(time));
        pool.give(frame.data);
    }
}

#[test]
fn output_size_scales_frames_down() {
    let Some(clips) = clips() else { return };
    let mut decoder =
        default_backend().open_video(&clips.h264_aac, HardwareDecode::Off).expect("open");
    decoder.set_output_size(Some((100, 75)));
    let mut pool = alterion_video::BufferPool::default();
    let frame = decoder.next_frame(&mut pool).expect("decode").expect("frame");
    assert_eq!((frame.width, frame.height), (100, 75));
    assert_eq!(frame.data.len(), 100 * 75 * 4);
}

#[test]
fn hardware_decode_falls_back_quietly() {
    let Some(clips) = clips() else { return };
    let mut decoder = default_backend().open_video(&clips.h264_aac, HardwareDecode::Auto).expect("open");
    let mut pool = alterion_video::BufferPool::default();
    let mut frames = 0;
    while let Some(frame) = decoder.next_frame(&mut pool).expect("decode") {
        assert_eq!((frame.width, frame.height), (320, 240));
        pool.give(frame.data);
        frames += 1;
    }
    assert_eq!(frames, 75);
    eprintln!("hardware decoding in use: {}", decoder.is_hardware());
}

#[test]
fn audio_decodes_continuously_seeks_exactly_and_changes_speed() {
    let Some(clips) = clips() else { return };
    let backend = default_backend();
    for path in [&clips.h264_aac, &clips.vp9_opus, &clips.av1_mp3] {
        let spec = AudioSpec { sample_rate: 48_000, channels: 2, speed: 1.0 };
        let mut decoder = backend.open_audio(path, spec).expect("open audio");
        let mut end = None;
        let mut total = 0.0;
        while let Some(chunk) = decoder.next_chunk(Vec::new()).expect("decode") {
            assert_eq!(chunk.channels, 2);
            assert!((chunk.media_per_frame - 1.0 / 48_000.0).abs() < 1e-12);
            if let Some(end) = end {
                let gap = (chunk.pts.as_secs_f64() - Duration::as_secs_f64(&end)).abs();
                assert!(gap < 0.002, "{}: a {gap} s gap between chunks", path.display());
            }
            total += chunk.frames() as f64 * chunk.media_per_frame;
            end = Some(chunk.end());
        }
        assert!((total - 3.0).abs() < 0.1, "{}: {total} s of sound", path.display());

        decoder.seek(secs(1.25)).expect("seek");
        let chunk = decoder.next_chunk(Vec::new()).expect("decode").expect("chunk");
        let error = (chunk.pts.as_secs_f64() - 1.25).abs();
        assert!(error < 0.001, "{}: seek landed {error} s off", path.display());

        decoder.set_speed(2.0).expect("speed");
        decoder.seek(secs(0.5)).expect("seek");
        let chunk = decoder.next_chunk(Vec::new()).expect("decode").expect("chunk");
        assert!((chunk.media_per_frame - 2.0 / 48_000.0).abs() < 1e-9);
    }
}

#[test]
fn a_file_without_sound_has_no_audio_stream() {
    let Some(clips) = clips() else { return };
    let spec = AudioSpec { sample_rate: 48_000, channels: 2, speed: 1.0 };
    let result = default_backend().open_audio(&clips.hevc, spec);
    assert!(matches!(result, Err(Error::NoStream(_))));
}

/// Plays `playback` on a made up clock in steps of `step`, waiting in real
/// time whenever the decoder has not caught up, until it ends or `limit`
/// of media time has passed. Returns every frame index shown and every
/// event.
fn drive(playback: &mut Playback, step: Duration, limit: Duration) -> (Vec<u32>, Vec<PlayerEvent>) {
    let start = Instant::now();
    let real_deadline = Instant::now() + Duration::from_secs(30);
    let mut elapsed = Duration::ZERO;
    let mut shown = Vec::new();
    let mut events = Vec::new();
    playback.play(start);
    while elapsed < limit {
        assert!(Instant::now() < real_deadline, "playback stalled");
        let tick = playback.tick(start + elapsed);
        if let Some(frame) = tick.frame {
            shown.push(counter_index(&frame));
        }
        let new_events = playback.take_events();
        let ended = new_events.contains(&PlayerEvent::Ended);
        events.extend(new_events);
        if ended {
            break;
        }
        if playback.is_buffering() {
            std::thread::sleep(Duration::from_millis(1));
        } else {
            elapsed += step;
        }
    }
    (shown, events)
}

fn silent() -> PlaybackOptions {
    PlaybackOptions { audio: false, hardware: HardwareDecode::Off, ..PlaybackOptions::default() }
}

#[test]
fn playback_runs_to_the_end_and_says_so() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    let (shown, events) = drive(&mut playback, Duration::from_millis(5), secs(10.0));
    assert!(events.contains(&PlayerEvent::Ended), "{events:?}");
    assert_eq!(playback.state(), PlaybackState::Ended);
    assert!(shown.windows(2).all(|pair| pair[0] < pair[1]), "frames out of order: {shown:?}");
    assert_eq!(shown.first(), Some(&0));
    assert_eq!(shown.last(), Some(&99));
    // A 5 ms tick against 40 ms frames shows every one.
    assert_eq!(shown.len(), 100, "{shown:?}");
}

#[test]
fn late_frames_are_dropped_rather_than_shown_late() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    // Ticks 100 ms apart against 40 ms frames: most frames are late.
    let (shown, events) = drive(&mut playback, Duration::from_millis(100), secs(10.0));
    assert!(events.contains(&PlayerEvent::Ended));
    assert!(shown.len() < 60, "{} frames shown", shown.len());
    assert!(shown.windows(2).all(|pair| pair[0] < pair[1]));
}

#[test]
fn trim_points_bound_playback() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    playback.set_trim(secs(1.0), Some(secs(2.0)), Instant::now());
    assert_eq!(playback.end(), Some(secs(2.0)));
    let (shown, events) = drive(&mut playback, Duration::from_millis(5), secs(10.0));
    assert!(events.contains(&PlayerEvent::Ended), "{events:?}");
    // The trim start's frame, in case the first frame of the file was shown
    // before the trim landed, then nothing outside the range.
    let in_range: Vec<_> = shown.iter().copied().skip_while(|index| *index < 25).collect();
    assert_eq!(in_range.first(), Some(&25), "{shown:?}");
    assert!(in_range.iter().all(|index| (25..50).contains(index)), "{shown:?}");
    assert!(*in_range.last().expect("frames") >= 48);
    assert_eq!(playback.position(Instant::now()), secs(2.0));
}

#[test]
fn looping_goes_back_to_the_trim_start() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    playback.set_trim(secs(1.0), Some(secs(1.4)), Instant::now());
    playback.set_looping(true);
    let (shown, events) = drive(&mut playback, Duration::from_millis(5), secs(1.5));
    let loops = events.iter().filter(|event| **event == PlayerEvent::Looped).count();
    assert!(loops >= 2, "{loops} loops in {events:?}");
    assert!(!events.contains(&PlayerEvent::Ended));
    assert_eq!(playback.state(), PlaybackState::Playing);
    let restarts = shown.windows(2).filter(|pair| pair[1] == 25 && pair[0] > 25).count();
    assert!(restarts >= 2, "{shown:?}");
}

/// Ticks until a pending seek or step has shown its frame.
fn settle(playback: &mut Playback) -> Option<u32> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut shown = None;
    while Instant::now() < deadline {
        let tick = playback.tick(Instant::now());
        if let Some(frame) = tick.frame {
            shown = Some(counter_index(&frame));
        }
        if tick.wake > Duration::from_millis(50) && shown.is_some() {
            return shown;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    shown
}

#[test]
fn paused_seeks_and_frame_steps_show_the_right_frame() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    assert_eq!(settle(&mut playback), Some(0), "a fresh clip shows its first frame");

    playback.seek(secs(2.0), SeekMode::Accurate, Instant::now());
    assert_eq!(settle(&mut playback), Some(50));
    assert!(playback.take_events().contains(&PlayerEvent::Seeked(secs(2.0))));

    playback.step(true, Instant::now());
    assert_eq!(settle(&mut playback), Some(51));
    playback.step(true, Instant::now());
    assert_eq!(settle(&mut playback), Some(52));
    playback.step(false, Instant::now());
    assert_eq!(settle(&mut playback), Some(51));

    playback.seek(secs(2.7), SeekMode::Keyframe, Instant::now());
    assert_eq!(settle(&mut playback), Some(50));
    assert_eq!(playback.position(Instant::now()), secs(2.0));
    assert_eq!(playback.state(), PlaybackState::Paused);
}

#[test]
fn playing_after_the_end_starts_over() {
    let Some(clips) = clips() else { return };
    let mut playback = Playback::open(&clips.counter, silent()).expect("open");
    playback.set_trim(secs(3.5), None, Instant::now());
    let (_, events) = drive(&mut playback, Duration::from_millis(5), secs(10.0));
    assert!(events.contains(&PlayerEvent::Ended));
    let (shown, _) = drive(&mut playback, Duration::from_millis(5), secs(0.2));
    assert_eq!(shown.first(), Some(&87), "{shown:?}");
}
