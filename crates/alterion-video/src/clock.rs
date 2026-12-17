//! The playback clock, and the pure decisions made against it: which frame
//! to show, and how loud and how opaque a moment of the clip is.
//!
//! Nothing here touches a thread, a device or a decoder, so all of it is
//! tested with made up instants.

use std::time::{Duration, Instant};

/// Below this, a correction from the audio device is timing noise from the
/// callback period and is ignored, so the picture does not judder.
const JITTER: f64 = 0.002;

/// Above this, the clock is wrong rather than drifting (a seek landed, the
/// device restarted) and jumps straight to what the device says.
const SNAP: f64 = 0.080;

/// Between the two, a quarter of the error is taken per report, which
/// pulls the clock in over a few callbacks without a visible step.
const PULL: f64 = 0.25;

/// Media time against wall time.
///
/// With sound, the audio device is the master: every callback reports which
/// media time it is about to play and when the listener will hear it, and
/// the clock follows. Without sound (a silent clip, no device, or the sound
/// ran out before the picture) it runs on the wall clock alone.
#[derive(Debug, Clone)]
pub struct PlaybackClock {
    origin_media: f64,
    origin_at: Instant,
    rate: f64,
    running: bool,
    /// The media time just past the last sample handed to the device. The
    /// clock never runs past it, so a starved audio device holds the
    /// picture back instead of letting it run ahead of the sound.
    audio_end: Option<f64>,
}

/// Seconds from `from` to `to`, negative when `to` is earlier. Audio reports
/// arrive stamped with the future instant the sound will be heard.
fn signed_seconds(from: Instant, to: Instant) -> f64 {
    if to >= from {
        to.duration_since(from).as_secs_f64()
    } else {
        -from.duration_since(to).as_secs_f64()
    }
}

impl PlaybackClock {
    /// A stopped clock at the start of the file.
    pub fn new(at: Instant) -> Self {
        Self { origin_media: 0.0, origin_at: at, rate: 1.0, running: false, audio_end: None }
    }

    fn unclamped(&self, at: Instant) -> f64 {
        if self.running {
            self.origin_media + signed_seconds(self.origin_at, at) * self.rate
        } else {
            self.origin_media
        }
    }

    /// The media time at `at`.
    pub fn now(&self, at: Instant) -> Duration {
        let mut seconds = self.unclamped(at);
        if let Some(end) = self.audio_end {
            seconds = seconds.min(end.max(self.origin_media));
        }
        Duration::from_secs_f64(seconds.max(0.0))
    }

    /// Whether the clock is advancing.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// The speed, as media seconds per wall second.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    fn rebase(&mut self, at: Instant) {
        self.origin_media = self.now(at).as_secs_f64();
        self.origin_at = at;
    }

    /// Starts advancing from wherever the clock stands.
    pub fn start(&mut self, at: Instant) {
        if !self.running {
            self.rebase(at);
            self.running = true;
        }
    }

    /// Stops advancing, holding the current time.
    pub fn stop(&mut self, at: Instant) {
        if self.running {
            self.rebase(at);
            self.running = false;
        }
    }

    /// Jumps to `position`. Whatever the device had queued belongs to the
    /// old position, so its limit goes too.
    pub fn set_position(&mut self, position: Duration, at: Instant) {
        self.origin_media = position.as_secs_f64();
        self.origin_at = at;
        self.audio_end = None;
    }

    /// Changes the speed without moving the current time.
    pub fn set_rate(&mut self, rate: f64, at: Instant) {
        self.rebase(at);
        self.rate = rate;
    }

    /// Takes a report from the audio device: the sample for media time
    /// `heard` will be heard at `heard_at`, and the device has been given
    /// sound up to `written_end`.
    pub fn sync_audio(&mut self, heard: Duration, heard_at: Instant, written_end: Duration) {
        if !self.running {
            return;
        }
        let heard = heard.as_secs_f64();
        let predicted = self.unclamped(heard_at);
        let drift = heard - predicted;
        if drift.abs() >= SNAP {
            self.origin_media = heard;
            self.origin_at = heard_at;
        } else if drift.abs() >= JITTER {
            self.origin_media = predicted + drift * PULL;
            self.origin_at = heard_at;
        }
        self.audio_end = Some(written_end.as_secs_f64());
    }

    /// The sound has ended: run on the wall clock from here.
    pub fn release_audio(&mut self) {
        self.audio_end = None;
    }
}

/// How far ahead of the clock a frame may be and still count as due, so a
/// frame due a hair after this vsync is not held for a whole extra one.
const DUE_EARLY: Duration = Duration::from_millis(2);

/// What [`pick_frame`] decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FramePick {
    /// The index of the frame to show now, if any is due.
    pub show: Option<usize>,
    /// How many frames before `show` are already late and are dropped
    /// without being shown.
    pub late: usize,
    /// How long until the next frame after the shown one is due.
    pub wait: Option<Duration>,
}

/// Chooses among queued frames, given their start times in order: the
/// latest one that is due is shown, every earlier one is dropped as late.
pub fn pick_frame(starts: &[Duration], now: Duration) -> FramePick {
    let due = now + DUE_EARLY;
    let shown = starts.iter().rposition(|start| *start <= due);
    let next = shown.map_or(0, |index| index + 1);
    FramePick {
        show: shown,
        late: shown.unwrap_or(0),
        wait: starts.get(next).map(|start| start.saturating_sub(now)),
    }
}

/// The volume and opacity curve of a trimmed clip with fades, the way
/// PowerPoint's Fade In and Fade Out durations work: ramps from silence and
/// transparency at the trim start, and back to them at the trim end.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Envelope {
    /// The trim start, where the fade in begins.
    pub start: Duration,
    /// The trim end, where the fade out finishes. Unknown for a file whose
    /// length the container does not state, and then there is no fade out.
    pub end: Option<Duration>,
    /// The fade in's length.
    pub fade_in: Duration,
    /// The fade out's length.
    pub fade_out: Duration,
}

impl Envelope {
    /// The gain from 0 to 1 at media time `at`.
    pub fn gain(&self, at: Duration) -> f32 {
        let mut gain = 1.0f64;
        if !self.fade_in.is_zero() {
            let into = at.saturating_sub(self.start).as_secs_f64();
            gain = gain.min(into / self.fade_in.as_secs_f64());
        }
        if let Some(end) = self.end
            && !self.fade_out.is_zero()
        {
            let left = end.saturating_sub(at).as_secs_f64();
            gain = gain.min(left / self.fade_out.as_secs_f64());
        }
        gain.clamp(0.0, 1.0) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    fn seconds(clock: &PlaybackClock, at: Instant) -> f64 {
        clock.now(at).as_secs_f64()
    }

    #[test]
    fn a_stopped_clock_holds_still() {
        let t0 = Instant::now();
        let clock = PlaybackClock::new(t0);
        assert_eq!(clock.now(t0 + ms(500)), Duration::ZERO);
        assert!(!clock.is_running());
    }

    #[test]
    fn a_running_clock_follows_the_wall_and_pauses() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        assert!((seconds(&clock, t0 + ms(250)) - 0.25).abs() < 1e-9);
        clock.stop(t0 + ms(250));
        assert!((seconds(&clock, t0 + ms(900)) - 0.25).abs() < 1e-9);
        clock.start(t0 + ms(1000));
        assert!((seconds(&clock, t0 + ms(1100)) - 0.35).abs() < 1e-9);
    }

    #[test]
    fn rate_scales_without_jumping() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        clock.set_rate(2.0, t0 + ms(100));
        assert!((seconds(&clock, t0 + ms(100)) - 0.1).abs() < 1e-9);
        assert!((seconds(&clock, t0 + ms(200)) - 0.3).abs() < 1e-9);
        clock.set_rate(0.5, t0 + ms(200));
        assert!((seconds(&clock, t0 + ms(400)) - 0.4).abs() < 1e-9);
        assert_eq!(clock.rate(), 0.5);
    }

    #[test]
    fn seeking_moves_the_clock_whether_running_or_not() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.set_position(Duration::from_secs(5), t0);
        assert_eq!(clock.now(t0 + ms(100)), Duration::from_secs(5));
        clock.start(t0 + ms(100));
        assert!((seconds(&clock, t0 + ms(600)) - 5.5).abs() < 1e-9);
    }

    #[test]
    fn tiny_audio_corrections_are_ignored() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        clock.sync_audio(ms(101), t0 + ms(100), ms(200));
        assert!((seconds(&clock, t0 + ms(150)) - 0.150).abs() < 1e-9);
    }

    #[test]
    fn small_drift_is_pulled_in_gradually() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        // The device says 20 ms more than the wall clock predicts.
        clock.sync_audio(ms(120), t0 + ms(100), ms(1000));
        let after = seconds(&clock, t0 + ms(100));
        assert!((after - 0.105).abs() < 1e-9, "{after}");
        // Repeated reports converge.
        for step in 1..40 {
            let at = t0 + ms(100 + step * 10);
            clock.sync_audio(ms(120 + step * 10), at, ms(2000));
        }
        let settled = seconds(&clock, t0 + ms(490));
        assert!((settled - 0.510).abs() < JITTER + 1e-6, "{settled}");
    }

    #[test]
    fn large_drift_snaps() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        clock.sync_audio(ms(3000), t0 + ms(100), ms(3100));
        assert!((seconds(&clock, t0 + ms(150)) - 3.05).abs() < 1e-9);
    }

    #[test]
    fn reports_stamped_in_the_future_are_understood() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        // Heard 40 ms from now, at media time 1 s: right now it is 0.96 s.
        clock.sync_audio(Duration::from_secs(1), t0 + ms(40), Duration::from_secs(2));
        assert!((seconds(&clock, t0) - 0.96).abs() < 1e-9);
    }

    #[test]
    fn a_starved_device_holds_the_clock_back() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.start(t0);
        clock.sync_audio(ms(0), t0, ms(50));
        assert_eq!(clock.now(t0 + ms(500)), ms(50));
        clock.release_audio();
        assert_eq!(clock.now(t0 + ms(500)), ms(500));
    }

    #[test]
    fn audio_reports_while_paused_change_nothing() {
        let t0 = Instant::now();
        let mut clock = PlaybackClock::new(t0);
        clock.sync_audio(Duration::from_secs(9), t0, Duration::from_secs(10));
        assert_eq!(clock.now(t0), Duration::ZERO);
    }

    #[test]
    fn the_latest_due_frame_is_shown_and_earlier_ones_dropped() {
        let starts = [ms(0), ms(40), ms(80), ms(120)];
        let pick = pick_frame(&starts, ms(90));
        assert_eq!(pick, FramePick { show: Some(2), late: 2, wait: Some(ms(30)) });
    }

    #[test]
    fn nothing_is_shown_before_the_first_frame_is_due() {
        let pick = pick_frame(&[ms(100), ms(140)], ms(50));
        assert_eq!(pick, FramePick { show: None, late: 0, wait: Some(ms(50)) });
        assert_eq!(pick_frame(&[], ms(50)).show, None);
    }

    #[test]
    fn a_frame_due_within_the_tolerance_counts() {
        let pick = pick_frame(&[ms(100)], ms(99));
        assert_eq!(pick.show, Some(0));
        assert_eq!(pick.wait, None);
    }

    #[test]
    fn fades_ramp_from_the_trim_points() {
        let envelope = Envelope {
            start: Duration::from_secs(2),
            end: Some(Duration::from_secs(10)),
            fade_in: Duration::from_secs(1),
            fade_out: Duration::from_secs(2),
        };
        assert_eq!(envelope.gain(Duration::from_secs(2)), 0.0);
        assert!((envelope.gain(ms(2500)) - 0.5).abs() < 1e-6);
        assert_eq!(envelope.gain(Duration::from_secs(5)), 1.0);
        assert!((envelope.gain(Duration::from_secs(9)) - 0.5).abs() < 1e-6);
        assert_eq!(envelope.gain(Duration::from_secs(10)), 0.0);
        assert_eq!(Envelope::default().gain(Duration::from_secs(3)), 1.0);
    }
}
