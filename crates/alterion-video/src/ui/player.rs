//! The gpui entity: owns a [`Playback`], ticks it on a timer, and turns
//! decoded frames into images the surface element paints.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{Context, EventEmitter, IntoElement, Render, RenderImage, Styled, Task, Window};

use super::surface::video_surface;
use crate::backend::SeekMode;
use crate::error::Error;
use crate::frame::VideoFrame;
use crate::info::MediaInfo;
use crate::playback::{Playback, PlaybackOptions, PlaybackState, PlayerEvent, SurfaceGeometry};
use crate::probe::Thumbnailer;

/// A picture ready to paint.
#[derive(Clone)]
pub(crate) struct Picture {
    pub image: Arc<RenderImage>,
    pub width: u32,
    pub height: u32,
    pub aspect: f64,
    pub composed: bool,
}

impl Picture {
    fn from_frame(frame: VideoFrame) -> Option<Self> {
        let VideoFrame { width, height, data, aspect, composed, .. } = frame;
        // gpui's image type is named RGBA but holds BGRA, which is what the
        // decoder wrote. The buffer moves in; nothing is copied.
        let buffer = image::RgbaImage::from_raw(width, height, data)?;
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        Some(Self { image, width, height, aspect, composed })
    }
}

/// Which slider of the control bar is being dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slider {
    Position,
    Volume,
}

/// Settings kept on the entity so they survive opening another file and
/// can be set before the file has loaded.
#[derive(Debug, Clone, Copy)]
struct Settings {
    trim_start: Duration,
    trim_end: Option<Duration>,
    fade_in: Duration,
    fade_out: Duration,
    looping: bool,
    rate: f64,
    volume: f32,
    muted: bool,
    autoplay: bool,
}

/// Retired images not yet released from the GPU atlas are capped, so a
/// player that keeps decoding while nothing paints it (scrolled off a
/// slide sorter, say) does not hold every frame since.
const MAX_RETIRED: usize = 4;

/// Plays one video file in a gpui window.
///
/// Emits [`PlayerEvent`]s. Render the entity itself for a bare picture that
/// fills its parent, place [`crate::video_surface`] for control over fit,
/// corners and rotation, and add [`crate::video_controls`] for a control bar.
pub struct VideoPlayer {
    options: PlaybackOptions,
    playback: Option<Playback>,
    path: Option<PathBuf>,
    error: Option<Error>,
    settings: Settings,
    picture: Option<Picture>,
    poster: Option<Picture>,
    poster_time: Option<Duration>,
    show_poster: bool,
    retired: Vec<Arc<RenderImage>>,
    pub(crate) dragging: Option<Slider>,
    resume_after_scrub: bool,
    ticker: Option<Task<()>>,
    loading: Option<Task<()>>,
    poster_task: Option<Task<()>>,
}

impl EventEmitter<PlayerEvent> for VideoPlayer {}

impl VideoPlayer {
    /// An empty player with the default backend, audio on and hardware
    /// decoding where available.
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::with_options(PlaybackOptions::default(), cx)
    }

    /// An empty player with the given options.
    pub fn with_options(options: PlaybackOptions, _cx: &mut Context<Self>) -> Self {
        Self {
            options,
            playback: None,
            path: None,
            error: None,
            settings: Settings {
                trim_start: Duration::ZERO,
                trim_end: None,
                fade_in: Duration::ZERO,
                fade_out: Duration::ZERO,
                looping: false,
                rate: 1.0,
                volume: 1.0,
                muted: false,
                autoplay: false,
            },
            picture: None,
            poster: None,
            poster_time: None,
            show_poster: true,
            retired: Vec::new(),
            dragging: None,
            resume_after_scrub: false,
            ticker: None,
            loading: None,
            poster_task: None,
        }
    }

    /// Opens a file. Probing runs on a background thread; the player emits
    /// [`PlayerEvent::Ready`] or [`PlayerEvent::Error`] when it is done.
    pub fn open(&mut self, path: impl Into<PathBuf>, cx: &mut Context<Self>) {
        let path = path.into();
        self.close(cx);
        self.path = Some(path.clone());
        let backend = Arc::clone(&self.options.backend);
        let probe_path = path.clone();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let probed = cx.background_executor().spawn(async move { backend.probe(&probe_path) }).await;
            let _ = this.update(cx, |player, cx| player.finish_open(path, probed, cx));
        }));
        if self.poster_time.is_some() {
            self.load_poster(cx);
        }
        cx.notify();
    }

    fn finish_open(&mut self, path: PathBuf, probed: crate::Result<MediaInfo>, cx: &mut Context<Self>) {
        self.loading = None;
        if self.path.as_ref() != Some(&path) {
            return;
        }
        let info = match probed {
            Ok(info) => info,
            Err(error) => {
                self.error = Some(error.clone());
                cx.emit(PlayerEvent::Error(error));
                cx.notify();
                return;
            }
        };
        let mut playback = Playback::with_info(&path, info, self.options.clone());
        let now = Instant::now();
        let settings = self.settings;
        playback.set_trim(settings.trim_start, settings.trim_end, now);
        playback.set_fades(settings.fade_in, settings.fade_out);
        playback.set_looping(settings.looping);
        playback.set_rate(settings.rate, now);
        playback.set_volume(settings.volume);
        playback.set_muted(settings.muted);
        if settings.autoplay {
            playback.play(now);
        }
        self.playback = Some(playback);
        self.start_ticker(cx);
        self.tick(cx);
    }

    /// Stops playback and forgets the file.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.playback = None;
        self.ticker = None;
        self.loading = None;
        self.poster_task = None;
        self.path = None;
        self.error = None;
        self.show_poster = true;
        for picture in [self.picture.take(), self.poster.take()].into_iter().flatten() {
            self.retire(picture.image);
        }
        cx.notify();
    }

    fn start_ticker(&mut self, cx: &mut Context<Self>) {
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                let Ok(wake) = this.update(cx, |player, cx| player.tick(cx)) else { break };
                cx.background_executor().timer(wake).await;
            }
        }));
    }

    /// Advances playback; returns how long until it has more to do.
    fn tick(&mut self, cx: &mut Context<Self>) -> Duration {
        let Some(playback) = self.playback.as_mut() else { return Duration::from_millis(100) };
        let tick = playback.tick(Instant::now());
        let events = playback.take_events();
        // A new frame repaints the picture and the time; a clip with no
        // picture still needs its time label moved on while it plays.
        let audio_only = playback.info().video.is_none();
        let mut changed = !events.is_empty() || (audio_only && playback.is_playing());
        if let Some(frame) = tick.frame {
            if let Some(picture) = Picture::from_frame(frame)
                && let Some(old) = self.picture.replace(picture)
            {
                self.retire(old.image);
            }
            changed = true;
        }
        for event in events {
            if let PlayerEvent::Error(error) = &event {
                self.error = Some(error.clone());
            }
            cx.emit(event);
        }
        if changed {
            cx.notify();
        }
        tick.wake
    }

    fn retire(&mut self, image: Arc<RenderImage>) {
        if self.retired.len() >= MAX_RETIRED {
            self.retired.remove(0);
        }
        self.retired.push(image);
    }

    /// Images replaced since the last paint, for the element to release
    /// from the window's atlas.
    pub(crate) fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// What the surface paints now: the poster before playback starts,
    /// otherwise the current frame.
    pub(crate) fn picture(&self) -> Option<&Picture> {
        let poster = self.poster.as_ref().filter(|_| self.show_poster);
        poster.or(self.picture.as_ref())
    }

    pub(crate) fn set_geometry(&mut self, geometry: SurfaceGeometry) {
        if let Some(playback) = self.playback.as_mut() {
            playback.set_geometry(geometry, Instant::now());
        }
    }

    fn with_playback(&mut self, cx: &mut Context<Self>, action: impl FnOnce(&mut Playback, Instant)) {
        if let Some(playback) = self.playback.as_mut() {
            action(playback, Instant::now());
            self.tick(cx);
        }
        cx.notify();
    }

    /// Starts or resumes. Before the file has loaded, plays once it has.
    pub fn play(&mut self, cx: &mut Context<Self>) {
        self.show_poster = false;
        if self.playback.is_none() {
            self.settings.autoplay = true;
        }
        self.with_playback(cx, |playback, at| playback.play(at));
    }

    /// Pauses on the current frame.
    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.settings.autoplay = false;
        self.with_playback(cx, |playback, at| playback.pause(at));
    }

    /// Play if paused, pause if playing.
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.is_playing() { self.pause(cx) } else { self.play(cx) }
    }

    /// Pauses, goes back to the trim start and shows the poster frame.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.settings.autoplay = false;
        self.show_poster = true;
        self.with_playback(cx, |playback, at| playback.stop(at));
    }

    /// Moves to `position`.
    pub fn seek(&mut self, position: Duration, mode: SeekMode, cx: &mut Context<Self>) {
        self.show_poster = false;
        self.with_playback(cx, |playback, at| playback.seek(position, mode, at));
    }

    /// Shows the next frame and pauses.
    pub fn step_forward(&mut self, cx: &mut Context<Self>) {
        self.show_poster = false;
        self.with_playback(cx, |playback, at| playback.step(true, at));
    }

    /// Shows the previous frame and pauses.
    pub fn step_backward(&mut self, cx: &mut Context<Self>) {
        self.show_poster = false;
        self.with_playback(cx, |playback, at| playback.step(false, at));
    }

    /// Sets the speed, 0.25 to 4.
    pub fn set_rate(&mut self, rate: f64, cx: &mut Context<Self>) {
        self.settings.rate = rate.clamp(0.25, 4.0);
        self.with_playback(cx, |playback, at| playback.set_rate(rate, at));
    }

    /// Whether to start over at the trim start at the end.
    pub fn set_looping(&mut self, looping: bool, cx: &mut Context<Self>) {
        self.settings.looping = looping;
        self.with_playback(cx, |playback, _| playback.set_looping(looping));
    }

    /// Sets the trim points (PowerPoint's Trim Video).
    pub fn set_trim(&mut self, start: Duration, end: Option<Duration>, cx: &mut Context<Self>) {
        self.settings.trim_start = start;
        self.settings.trim_end = end;
        self.with_playback(cx, |playback, at| playback.set_trim(start, end, at));
    }

    /// Sets the fade in and fade out lengths. The picture fades through
    /// transparency and the sound through silence.
    pub fn set_fades(&mut self, fade_in: Duration, fade_out: Duration, cx: &mut Context<Self>) {
        self.settings.fade_in = fade_in;
        self.settings.fade_out = fade_out;
        self.with_playback(cx, |playback, _| playback.set_fades(fade_in, fade_out));
    }

    /// Sets the volume, 0 to 1.
    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let volume = volume.clamp(0.0, 1.0);
        self.settings.volume = volume;
        self.with_playback(cx, |playback, _| playback.set_volume(volume));
    }

    /// Mutes or unmutes.
    pub fn set_muted(&mut self, muted: bool, cx: &mut Context<Self>) {
        self.settings.muted = muted;
        self.with_playback(cx, |playback, _| playback.set_muted(muted));
    }

    /// Chooses the poster frame: the still shown before playback starts and
    /// after [`VideoPlayer::stop`]. `None` shows the first frame instead.
    pub fn set_poster_time(&mut self, time: Option<Duration>, cx: &mut Context<Self>) {
        self.poster_time = time;
        if let Some(old) = self.poster.take() {
            self.retire(old.image);
        }
        self.poster_task = None;
        if time.is_some() {
            self.load_poster(cx);
        }
        cx.notify();
    }

    fn load_poster(&mut self, cx: &mut Context<Self>) {
        let (Some(path), Some(time)) = (self.path.clone(), self.poster_time) else { return };
        let backend = Arc::clone(&self.options.backend);
        self.poster_task = Some(cx.spawn(async move |this, cx| {
            let frame = cx
                .background_executor()
                .spawn(async move {
                    let mut thumbnailer = Thumbnailer::open_with(backend, &path)?;
                    // A poster is shown at most full screen.
                    thumbnailer.set_max_size(Some((3840, 2160)));
                    thumbnailer.frame_at(time)
                })
                .await;
            let _ = this.update(cx, |player, cx| {
                player.poster_task = None;
                match frame {
                    Ok(frame) => player.poster = Picture::from_frame(frame),
                    Err(error) => cx.emit(PlayerEvent::Error(error)),
                }
                cx.notify();
            });
        }));
    }

    /// Takes input from the control bar's sliders. Dragging the scrubber
    /// seeks to keyframes so it keeps up, and lands accurately on release;
    /// playback pauses while it is held.
    pub(crate) fn slide(&mut self, slider: Slider, fraction: f32, released: bool, cx: &mut Context<Self>) {
        let fraction = fraction.clamp(0.0, 1.0);
        match slider {
            Slider::Volume => {
                self.set_volume(fraction, cx);
                if fraction > 0.0 && self.settings.muted {
                    self.set_muted(false, cx);
                }
            }
            Slider::Position => {
                let (start, end) = (self.trim_start(), self.end().unwrap_or_default());
                let span = end.saturating_sub(start).as_secs_f64();
                let target = start + Duration::from_secs_f64(span * f64::from(fraction));
                if !released && self.dragging.is_none() {
                    self.resume_after_scrub = self.is_playing();
                    self.pause(cx);
                }
                let mode = if released { SeekMode::Accurate } else { SeekMode::Keyframe };
                self.seek(target, mode, cx);
                if released && std::mem::take(&mut self.resume_after_scrub) {
                    self.play(cx);
                }
            }
        }
        self.dragging = if released { None } else { Some(slider) };
    }

    /// What the probe found, once the file has loaded.
    pub fn info(&self) -> Option<&MediaInfo> {
        self.playback.as_ref().map(Playback::info)
    }

    /// The engine, for anything this wrapper does not expose.
    pub fn playback(&self) -> Option<&Playback> {
        self.playback.as_ref()
    }

    /// The file, once one has been opened.
    pub fn path(&self) -> Option<&PathBuf> {
        self.path.as_ref()
    }

    /// The last error, if any.
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Whether the file is still being probed.
    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    /// Where playback stands. Paused until a file has loaded.
    pub fn state(&self) -> PlaybackState {
        self.playback.as_ref().map_or(PlaybackState::Paused, Playback::state)
    }

    /// Whether the clip is playing.
    pub fn is_playing(&self) -> bool {
        self.state() == PlaybackState::Playing
    }

    /// Whether the picture has fallen behind while playing, or the file is
    /// still loading.
    pub fn is_buffering(&self) -> bool {
        self.is_loading() || self.playback.as_ref().is_some_and(Playback::is_buffering)
    }

    /// The current position.
    pub fn position(&self) -> Duration {
        self.playback.as_ref().map_or(self.settings.trim_start, |playback| playback.position(Instant::now()))
    }

    /// The file's whole length.
    pub fn duration(&self) -> Option<Duration> {
        self.playback.as_ref().and_then(Playback::duration)
    }

    /// Where playback ends: the trim end or the file's end.
    pub fn end(&self) -> Option<Duration> {
        self.playback.as_ref().and_then(Playback::end).or(self.settings.trim_end)
    }

    /// The trim start.
    pub fn trim_start(&self) -> Duration {
        self.settings.trim_start
    }

    /// The volume, 0 to 1.
    pub fn volume(&self) -> f32 {
        self.settings.volume
    }

    /// Whether sound is muted.
    pub fn is_muted(&self) -> bool {
        self.settings.muted
    }

    /// Whether playback loops.
    pub fn is_looping(&self) -> bool {
        self.settings.looping
    }

    /// The playback rate.
    pub fn rate(&self) -> f64 {
        self.settings.rate
    }

    /// The chosen poster time.
    pub fn poster_time(&self) -> Option<Duration> {
        self.poster_time
    }

    /// The picture's opacity under the fades, 0 to 1. Fades apply while
    /// playing only: a clip at rest on a slide shows its picture, as
    /// PowerPoint does, rather than the transparent first instant of a
    /// fade in.
    pub fn opacity(&self) -> f32 {
        match &self.playback {
            Some(playback) if playback.is_playing() => {
                playback.envelope().gain(playback.position(Instant::now()))
            }
            _ => 1.0,
        }
    }
}

impl Render for VideoPlayer {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        video_surface(&cx.entity()).size_full()
    }
}
