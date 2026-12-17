# alterion-video

Video playback for gpui, shared by the Alterion office apps. Open Deck uses it
for video on slides; Docs, Sheets and Project can embed it the same way.

```rust
let player = cx.new(|cx| {
    let mut player = VideoPlayer::new(cx);
    player.open("clip.mp4", cx);
    player.set_trim(Duration::from_secs(2), Some(Duration::from_secs(9)), cx);
    player.set_fades(Duration::from_millis(500), Duration::from_millis(500), cx);
    player.set_poster_time(Some(Duration::from_secs(3)), cx);
    player
});

// In a render method:
div()
    .child(video_surface(&player).fit(ObjectFit::Cover).corner_radius(px(8.0)).size_full())
    .child(video_controls(&player))
```

Without a window, for import dialogs and slide thumbnails:

```rust
let info = alterion_video::probe("clip.mp4")?;          // duration, size, codecs, rotation
let still = alterion_video::thumbnail("clip.mp4", Duration::from_secs(3), Some((320, 180)))?;
still.to_rgba_image().save("poster.png")?;
```

`examples/play.rs` plays a file in a window:
`cargo run -p alterion-video --example play -- clip.mp4`.

## What it does

| Area | Detail |
| --- | --- |
| Entity | `VideoPlayer`, emits `PlayerEvent` (ready, state, buffering, seeked, looped, ended, error, audio unavailable) |
| Element | `video_surface`: object-fit contain, cover or fill, rounded corners, letterbox colour, rotation for rotated slide shapes, fade opacity |
| Controls | play, pause, stop, seek (accurate or keyframe), frame step both ways, rate 0.25 to 4, loop, trim start and end, fade in and out, poster frame, volume, mute |
| Control bar | `video_controls`: play and pause, scrubber (keyframe seeks while dragging, accurate on release), time, mute, volume; Alterion dark and light palettes |
| Probe | `probe`, `thumbnail`, `Thumbnailer` (several stills from one open file); no window, no audio device |
| Engine | `Playback`, the same engine without gpui, driven by `tick(Instant)` |

## How it works

```text
                       +--------------------+        frames (BGRA, display size)
  file --open #1-----> | video thread       | ---->  bounded queue (<= 96 MB)  ---+
                       | demux, decode,     |  <---- returned buffers (pool)      |
                       | scale, turn        |                                     v
                       +--------------------+                          Playback::tick(now)
                                                                       pick due frame,
                       +--------------------+        chunks (f32)      drop late ones
  file --open #2-----> | audio thread       | ---->  ~0.5 s queue  -->  cpal callback
                       | demux, decode,     |  <---- spent buffers      |  volume, mute, fades,
                       | resample to device |                           |  trim end
                       +--------------------+                           v
                                                              PlaybackClock (audio master)
```

- **Two readers.** The file is opened once per stream, as egui-video does. A
  full picture queue can then never stop sound from being read, which is the
  usual way a one-demuxer player deadlocks: the audio clock waits for video
  that waits for queue space. The cost is a second file handle.
- **Audio is the master clock.** Every device callback reports which media
  time it is about to play and when it will be heard (cpal's playback
  timestamp). The clock follows: noise under 2 ms is ignored, drift under
  80 ms is pulled in a quarter at a time, anything larger snaps. The clock
  never runs past the last sample written, so a starved device holds the
  picture back. Without sound (silent clip, no device, sound ran out, trimmed
  off) it runs on the wall clock.
- **Frames.** `pick_frame` shows the latest due frame and drops earlier ones
  unshown. Frames are decoded at the size they are painted (the element
  reports its device-pixel box), never above the source size, so a 4K clip in
  a small slide box costs what a small clip costs. The queue is capped by bytes
  (two frames at 4K, eight at 1080p).
- **Buffers.** Pixels are converted straight into a pooled `Vec<u8>` and that
  vector becomes the gpui `RenderImage` without a copy. Dropped frames and
  scratch buffers go back to the pool. Audio storage moves back and forth
  between the decoder and the callback, which never allocates or frees.
- **Seeks** bump an epoch under the queue lock, so anything decoded for the
  old position is recycled, never shown. The old picture stays up until the
  new one lands (no black flash).
- **Rotation.** gpui paints images axis-aligned only. Quarter turns from the
  file's display matrix are applied on the decode thread. An arbitrary turn of
  the box (`.rotation(deg)`) is composed on the decode thread too, with
  bilinear sampling and antialiased rounded corners, at painted size.

## Backend: FFmpeg

The backend sits behind `MediaBackend`, `VideoDecoder` and `AudioDecoder`, so
it can be replaced. The one shipped is FFmpeg 5.1 to 9.x through
[`ffmpeg-the-third`](https://crates.io/crates/ffmpeg-the-third) 6.0, linked
dynamically.

| | FFmpeg (ffmpeg-the-third) | GStreamer (gstreamer-rs) | Pure Rust | OS decoders (Media Foundation, AVFoundation) |
| --- | --- | --- | --- | --- |
| H.264, H.265, VP9, AV1 | all, in one LGPL build (AV1 through dav1d, BSD) | only through plugins, and H.264/H.265 software decode is gst-libav, which is FFmpeg | AV1 (rav1d) only; no production H.264 or H.265 | H.264 and H.265 yes; VP9 and AV1 depend on OS version and extensions |
| AAC, Opus, MP3 | all built in | plugins | Symphonia covers AAC, MP3 (Opus partly) | AAC, MP3; Opus varies |
| mp4, mkv, webm, mov | all | plugins | partial demuxers | mp4 and mov; mkv and webm vary |
| Windows shipping | 5 DLLs next to the exe | a GStreamer runtime (hundreds of MB of plugins and a registry) or a hand-picked plugin set | nothing | nothing |
| macOS shipping | 5 dylibs in `Contents/Frameworks` | the GStreamer framework | nothing | nothing |
| Licence | LGPL with `--disable-gpl`; dynamic linking is fine | LGPL core, plugins vary (ugly and some bad are GPL or patent-encumbered) | permissive | OS licence |
| Build | headers and import libs, `FFMPEG_DIR` | pkg-config and the SDK | none | per-OS code (`windows`, `objc2`) |
| Hardware decode | VA-API, D3D11VA, VideoToolbox through one `hw_device_ctx` | per-platform plugins (va, d3d11, vtdec) | none | yes |
| Control over sync | full: we own the clock | the pipeline owns the clock | full | partial |

FFmpeg wins on the requirement that matters most for an office suite: every
file a user drops on a slide plays, on every OS, from one code path. GStreamer
would decode H.264 through FFmpeg anyway (gst-libav) while adding a plugin
registry to ship. The pure Rust stack cannot decode H.264 or H.265, which is
most of the video people have. OS decoders are the attractive later option
(no DLLs, no codec patents of our own; see below), and the trait is there so
one can be added without touching playback.

### Prior art: egui-video

[egui-video](https://github.com/n00kii/egui-video) also uses ffmpeg-the-third
and also opens one input per stream. It decodes on timers at the stream's frame
rate, sends audio through SDL2 and a ring buffer, keeps elapsed times in shared
cells, and uploads every frame as a fresh `ColorImage`. What is different here:
cpal instead of SDL2 (no C dependency), the audio callback's playback
timestamp as the master clock with smoothing, frames chosen by the clock with
late ones dropped (rather than decoded on a timer), seek epochs, byte-capped
queues, decoding at display size, and pooled buffers.

## Shipping

The crate links FFmpeg's `avutil`, `avcodec`, `avformat`, `swscale` and
`swresample` (no `avdevice`, no `avfilter`). The FFmpeg must be built
**without `--enable-gpl` and `--enable-nonfree`**, which keeps it LGPL (v2.1,
or v3 with `--enable-version3`). Dynamic linking satisfies the LGPL as long as
users can swap the DLLs: ship them as separate files, credit FFmpeg, include
the LGPL text and say where the FFmpeg source (and our configure line) is.

**Codec patents are a separate question from the licence.** H.264, H.265 and
AAC are patent-pooled. The LGPL does not grant patent rights. Shipping
FFmpeg's own H.264/H.265 decoders is what VLC and many other apps do, but it
is a legal decision for Alterion, not a technical one. An OS-decoder backend avoids it, because Microsoft and Apple licence
their decoders.

### Windows

- Build with the MSVC toolchain on Windows: set `FFMPEG_DIR` to an FFmpeg
  "shared" dev build (it needs `include/` and `lib/*.lib`). The
  [BtbN builds](https://github.com/BtbN/FFmpeg-Builds/releases) publish
  `ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip`, which works as is.
  `vcpkg install ffmpeg[avcodec,avformat,swscale,swresample,dav1d]:x64-windows`
  also works, and the build script finds vcpkg on its own.
- bindgen needs `libclang` (`LIBCLANG_PATH` if it is not on `PATH`).
- Ship next to the exe: `avcodec-63.dll`, `avformat-63.dll`, `avutil-61.dll`,
  `swscale-10.dll`, `swresample-7.dll` (names follow the FFmpeg major
  version). The BtbN LGPL build's five come to about 124 MB, mostly encoders
  and filters nobody needs here. A decoders-only configure
  (`--disable-everything` plus the decoders, demuxers and parsers for the
  formats above, `--enable-libdav1d`, `--enable-d3d11va`) is in the low tens of
  MB.
- Hardware decode uses D3D11VA. Audio goes through WASAPI (cpal), which needs
  nothing extra.

**Cross-checking from Linux.** `cargo check --target x86_64-pc-windows-gnu`
runs FFmpeg's build script, which needs Windows headers and import libraries;
`pkg-config` cannot find them when cross-compiling, so the plain command
fails in `ffmpeg-sys-the-third`'s build script. Point `FFMPEG_DIR` at the BtbN
build and it passes (needs `x86_64-w64-mingw32-gcc` and clang, both used by
the build script):

```sh
curl -LO https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip
unzip ffmpeg-n9.1-latest-win64-lgpl-shared-9.1.zip -d ~/ffmpeg-win64
FFMPEG_DIR=~/ffmpeg-win64/ffmpeg-n9.1-latest-win64-lgpl-shared-9.1 \
  cargo check --workspace --all-targets --target x86_64-pc-windows-gnu
```

Do not set `FFMPEG_DIR` globally (for example in `.cargo/config.toml`): it
applies to every target, and a Linux build would then try to link the
Windows libraries.

### macOS

- Do not ship Homebrew's FFmpeg: it is built with `--enable-gpl` (x264,
  x265). Build FFmpeg yourself, for both `arm64` and `x86_64` (or `lipo` them):
  `--enable-shared --disable-programs --disable-gpl --disable-nonfree
  --enable-videotoolbox --enable-audiotoolbox --enable-libdav1d`, plus the
  decoders-only trimming above.
- Put the dylibs in `Contents/Frameworks`, set each one's install name to
  `@rpath/libavcodec.NN.dylib` (`install_name_tool -id`), fix their references
  to each other (`install_name_tool -change`), add
  `-rpath @executable_path/../Frameworks` to the app's link, and sign every
  dylib with the hardened runtime before notarising the app.
- Build with `FFMPEG_DIR` pointing at that install, or `PKG_CONFIG_PATH` at its
  `lib/pkgconfig`.
- Hardware decode uses VideoToolbox; audio goes through Core Audio (cpal).

### Linux

The distribution's FFmpeg is found with pkg-config, and packages depend on
`libavcodec`, `libavformat`, `libswscale` and `libswresample`. Distribution
builds are often GPL (the one on the development machine is); that is fine for
a distro package, where the user installs FFmpeg, but an AppImage or Flatpak
that bundles FFmpeg needs an LGPL build like the other platforms. cpal needs
ALSA (`libasound2`). Hardware decode tries VA-API and falls back quietly.

## Tests

`cargo test --workspace` runs:

- Pure unit tests: the clock (pause, rate, seek, audio sync with jitter, pull
  and snap, future-stamped reports, starvation), frame picking, fades, object
  fit, decode sizing, quarter turns, arbitrary rotation and rounded corners,
  the buffer pool, the audio callback (mixing, volume, mute, trim end, clock
  reports), time formatting.
- Media tests (`tests/media.rs`): clips are made at test time with the ffmpeg
  CLI into Cargo's test temp dir: H.264 and AAC in mp4, VP9 and Opus in webm,
  AV1 and MP3 in mkv, H.265 in mov, a rotated mp4, and a lossless counter clip
  whose every frame says its own number. They cover probe, display matrix
  rotation, bad input, thumbnails at timestamps and at sizes, every codec,
  accurate and keyframe seeks, output scaling, hardware fallback, audio
  continuity, seek precision and speed, playback to the end, late frame
  dropping, trim, loop, paused seeks and frame steps, and replaying after the
  end. They skip with a message when the ffmpeg CLI is missing.
- Tests never open an audio device or a window.

## Limits and next steps

- gpui offers no way to take a `RenderImage`'s pixels back, so each
  *presented* frame's buffer is a new allocation (dropped frames and scratch
  buffers are pooled). At 4K that is a 33 MB `mmap` per shown frame. A small
  gpui patch (an `into_frames` on `RenderImage`, or a texture update API) would
  close this; so would a GPU YUV path, which would also drop the CPU colour
  conversion.
- Colour conversion (`sws_scale`) is single threaded on the video thread:
  about 5 to 10 ms for a 4K frame, fine for 4K60 on a desktop CPU, tight on a
  laptop without hardware decode.
- Rate changes resample the sound, so pitch moves with speed. Pitch-preserving
  tempo would need `avfilter`'s `atempo` or a Rust time stretcher.
- The poster frame is not rotated for a rotated box; frames are.
- Hardware decode copies frames back to system memory before conversion.
- No subtitles, no network streams beyond what FFmpeg opens from a URL.
- Not exercised on Windows or macOS hardware yet; only cross-checked.
