//! The splash launcher: a small floating window of a fixed size, laid out like
//! the application's own start-up screen. The product name sits on the left
//! over a hairline progress bar, the application's drawing
//! (`AppIdentity::launcher_art`) in a side panel on the right, in the dark
//! palette.
//!
//! A library, so each application's launcher is a binary of a few lines that
//! sets its identity and calls [`run`].
//!
//! It is the first thing anybody sees, and the editor's window is the second:
//!
//! ```text
//!   launcher window up
//!     1. <slug> --update               newer release? install it
//!     2. <slug> [file]                 starts, loads, writes READY,
//!                                      then waits for GO
//!     3. READY seen                    bar fills, splash fades
//!     4. splash gone                   GO written, launcher exits,
//!                                      the editor opens its window
//! ```
//!
//! Every wait has a ceiling, and the clock that enforces it is a timer rather
//! than the drawing of frames, so a window the compositor never shows cannot
//! keep the launcher alive.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use web_time::Instant;

use gpui::{
    App, Bounds, Context, Hsla, Render, Window, WindowBackgroundAppearance,
    WindowBounds, WindowDecorations, WindowKind, WindowOptions, canvas, div, point, prelude::*,
    px, quad, rgb, size,
};
use gpui_platform::application;

/// The window, fixed: it is neither resized nor maximised, so tiling window
/// managers float it at this size.
const W: f32 = 640.0;
const H: f32 = 380.0;
const RADIUS: f32 = 12.0;
/// Seconds the splash shows at least.
const MIN_SHOW: f32 = 1.7;
/// Seconds the splash lingers once the editor is ready.
const AFTER_READY: f32 = 0.4;
/// Seconds an update may take, download included, before it is abandoned and
/// the installed version is started instead.
const UPDATE_TIMEOUT: f32 = 120.0;
/// Seconds the editor may take to say it is ready before the splash closes
/// anyway. The editor opens its window on its own when no GO ever comes.
const READY_TIMEOUT: f32 = 25.0;
/// Seconds an error stays on screen before the launcher gives up.
const ERROR_SHOW: f32 = 6.0;
/// Seconds the closing fade takes.
const FADE: f32 = 0.3;

// The application's dark palette (`--bg`, `--surface-2`, `--line`, `--ink`,
// `--ink-faint`, `--accent`, `--accent-bright`).
pub const BG: u32 = 0x0d0f10;
pub const SURFACE_2: u32 = 0x131718;
pub const LINE: u32 = 0x27302f;
pub const INK: u32 = 0xd8e7e8;
pub const INK_FAINT: u32 = 0x5f7676;
pub const ACCENT_BRIGHT: u32 = 0xa5d3d3;

/// The art panel's width, and the art's native size inside it.
const ART_W: f32 = 268.0;
const BAR_W: f32 = 240.0;

/// The sheet's own colour (`--paper`).
pub const PAPER: u32 = 0x15191a;

/// The application's accent, `AppIdentity::accent`.
fn accent() -> u32 {
    crate::identity::get().accent
}

/// A palette colour at `alpha`.
pub fn colour(hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(hex).into();
    c.a = alpha;
    c
}

/// Where the editor binary sits: beside this one, else on `PATH`.
fn editor_program() -> PathBuf {
    let name = format!("{}{}", crate::identity::get().slug, std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join(&name)))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// A child process and the last line it printed, read on a thread of its own
/// so a slow download never stalls the window.
struct Watched {
    child: Child,
    last: Arc<Mutex<String>>,
}

impl Watched {
    fn spawn(mut command: Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let last = Arc::new(Mutex::new(String::new()));
        if let Some(out) = child.stdout.take() {
            let last = last.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Ok(mut slot) = last.lock() {
                        *slot = line;
                    }
                }
            });
        }
        Ok(Self { child, last })
    }

    fn last(&self) -> String {
        self.last.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Whether it has finished.
    fn finished(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

/// Where the launcher is in its sequence.
enum Phase {
    /// `--update` is running.
    Updating { since: f32, run: Watched },
    /// The editor is starting and has not said it is ready.
    Starting { since: f32, editor: Child },
    /// The editor is ready, or gave up, or handed the file to a copy already
    /// open; the splash finishes its bar and fades.
    Closing { from: f32 },
    /// Something went wrong that is worth reading before the window goes.
    Failed { since: f32, why: String },
}

struct Launcher {
    started: Instant,
    open_arg: Option<String>,
    ready_file: PathBuf,
    go_file: PathBuf,
    phase: Phase,
    status: String,
    /// Progress at the moment the current phase began, so the bar never
    /// jumps backwards between phases.
    progress_floor: f32,
    progress: f32,
}

impl Launcher {
    fn new(open_arg: Option<String>, cx: &mut Context<Self>) -> Self {
        let pid = std::process::id();
        let prefix = crate::identity::get().env_prefix.to_ascii_lowercase();
        let ready_file = std::env::temp_dir().join(format!("{prefix}-ready-{pid}"));
        let go_file = std::env::temp_dir().join(format!("{prefix}-go-{pid}"));
        let _ = alterion_fs::remove_file(&ready_file);
        let _ = alterion_fs::remove_file(&go_file);

        // The clock. It runs whether or not frames are drawn.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                let going = this.update(cx, |launcher, cx| {
                    let going = launcher.tick(cx);
                    cx.notify();
                    going
                });
                if !matches!(going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();

        let mut launcher = Self {
            started: Instant::now(),
            open_arg,
            ready_file,
            go_file,
            phase: Phase::Closing { from: 0.0 },
            status: "Checking for updates".into(),
            progress_floor: 0.0,
            progress: 0.0,
        };
        let mut update = Command::new(editor_program());
        update.arg("--update");
        launcher.phase = match Watched::spawn(update) {
            Ok(run) => Phase::Updating { since: 0.0, run },
            // No editor to ask means no editor to start either.
            Err(why) => Phase::Failed {
                since: 0.0,
                why: format!("Could not start the editor: {why}"),
            },
        };
        launcher
    }

    fn now(&self) -> f32 {
        self.started.elapsed().as_secs_f32()
    }

    fn enter(&mut self, phase: Phase) {
        self.progress_floor = self.progress;
        self.phase = phase;
    }

    fn start_editor(&mut self, t: f32) {
        let mut cmd = Command::new(editor_program());
        if let Some(arg) = &self.open_arg {
            cmd.arg(arg);
        }
        let prefix = crate::identity::get().env_prefix;
        cmd.env(format!("{prefix}_READY_FILE"), &self.ready_file);
        cmd.env(format!("{prefix}_GO_FILE"), &self.go_file);
        match cmd.spawn() {
            Ok(editor) => {
                self.status = "Starting".into();
                self.enter(Phase::Starting { since: t, editor });
            }
            Err(why) => self.enter(Phase::Failed {
                since: t,
                why: format!("Could not start the editor: {why}"),
            }),
        }
    }

    /// One step of the sequence. Returns whether the launcher keeps running.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let t = self.now();
        match &mut self.phase {
            Phase::Updating { since, run } => {
                let since = *since;
                let line = run.last();
                if !line.is_empty() {
                    self.status = describe(&line);
                }
                let done = run.finished();
                let late = t - since > UPDATE_TIMEOUT;
                if late && !done {
                    let _ = run.child.kill();
                }
                // A downloaded installer replaces this program and the
                // editor, and starts nothing itself: the launcher steps aside
                // and the next start is the new version.
                if done && line.starts_with("installer ") {
                    self.status = "Installing the update. Start Alterion again when it finishes.".into();
                    self.enter(Phase::Closing { from: t + 1.6 });
                } else if done || late {
                    self.start_editor(t);
                }
                self.progress = self.progress_floor + 0.25 * ease(t - since, 2.0);
            }
            Phase::Starting { since, editor } => {
                let since = *since;
                let ready = self.ready_file.exists();
                // An editor that exits without saying it is ready handed the
                // file to a copy that was already open. Nothing left to wait for.
                let gone = !matches!(editor.try_wait(), Ok(None));
                if ready || gone || t - since > READY_TIMEOUT {
                    let _ = alterion_fs::remove_file(&self.ready_file);
                    self.status = "Ready".into();
                    let from = (t + AFTER_READY).max(MIN_SHOW);
                    self.enter(Phase::Closing { from });
                } else {
                    self.progress = self.progress_floor + (0.9 - self.progress_floor) * ease(t - since, 1.5);
                }
            }
            Phase::Closing { from } => {
                let from = *from;
                let k = ((t - (from - AFTER_READY)) / AFTER_READY.max(0.01)).clamp(0.0, 1.0);
                self.progress = self.progress_floor + (1.0 - self.progress_floor) * k;
                if t >= from + FADE {
                    // GO only once the splash is gone, so the editor's window
                    // is never on screen at the same time as this one.
                    let _ = alterion_fs::write(&self.go_file, b"go");
                    cx.quit();
                    return false;
                }
            }
            Phase::Failed { since, why } => {
                self.status = why.clone();
                if t - *since > ERROR_SHOW {
                    cx.quit();
                    return false;
                }
            }
        }
        true
    }

    fn opacity(&self) -> f32 {
        match self.phase {
            Phase::Closing { from } => 1.0 - ((self.now() - from) / FADE).clamp(0.0, 1.0),
            _ => 1.0,
        }
    }
}

/// Eases from 0 toward 1, reaching about two thirds after `scale` seconds.
fn ease(t: f32, scale: f32) -> f32 {
    1.0 - (-t.max(0.0) / scale).exp()
}

/// The words for one line of `--update` output.
fn describe(line: &str) -> String {
    let (word, rest) = line.split_once(' ').unwrap_or((line, ""));
    match word {
        "checking" => "Checking for updates".into(),
        "installing" => format!("Downloading version {rest}"),
        "installed" => format!("Updated to version {rest}"),
        "installer" => format!("Installing version {rest}"),
        "available" => format!("Version {rest} is available"),
        _ => "Starting".into(),
    }
}

/// A rectangle of the art, in its native coordinates, scaled and placed.
pub fn paint_rect(
    origin: (f32, f32),
    scale: f32,
    (x, y, w, h): (f32, f32, f32, f32),
    radius: f32,
    fill: Hsla,
    border: Option<Hsla>,
    window: &mut Window,
) {
    let (border_width, border_colour) = match border {
        Some(colour) => (1.0, colour),
        None => (0.0, gpui::transparent_black()),
    };
    window.paint_quad(quad(
        Bounds::new(
            point(px(origin.0 + x * scale), px(origin.1 + y * scale)),
            size(px(w * scale), px(h * scale)),
        ),
        px(radius),
        fill,
        border_width,
        border_colour,
        Default::default(),
    ));
}

impl Render for Launcher {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let identity = crate::identity::get();
        let art = identity.launcher_art;
        let (native_w, native_h) = art.native;
        let scale = (ART_W - 28.0) / native_w;
        let art_x = (ART_W - native_w * scale) / 2.0;
        let art_y = (H - native_h * scale) / 2.0;
        let failed = matches!(self.phase, Phase::Failed { .. });

        div()
            .size_full()
            .opacity(self.opacity())
            .child(
                div()
                    .size_full()
                    .flex()
                    .rounded(px(RADIUS))
                    .overflow_hidden()
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .justify_center()
                            .gap(px(10.0))
                            .px(px(44.0))
                            .child(div().text_color(rgb(INK)).text_size(px(36.0)).child("ALTERION"))
                            .child(
                                div()
                                    .pl(px(3.0))
                                    .text_size(px(14.0))
                                    .text_color(rgb(INK_FAINT))
                                    .child(spaced(identity.short)),
                            )
                            .child(
                                div()
                                    .pl(px(3.0))
                                    .mt(px(6.0))
                                    .text_size(px(11.5))
                                    .text_color(rgb(INK_FAINT))
                                    .child(format!("Version {}", identity.version)),
                            )
                            .child(
                                div()
                                    .w(px(BAR_W))
                                    .h(px(3.0))
                                    .ml(px(3.0))
                                    .mt(px(12.0))
                                    .mb(px(4.0))
                                    .rounded(px(2.0))
                                    .bg(colour(INK, 0.09))
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(px(BAR_W * self.progress.clamp(0.0, 1.0)))
                                            .rounded(px(2.0))
                                            .bg(rgb(if failed { 0x9d474d } else { accent() })),
                                    ),
                            )
                            .child(
                                div()
                                    .pl(px(3.0))
                                    .w(px(BAR_W + 40.0))
                                    .text_size(px(11.0))
                                    .text_color(rgb(INK_FAINT))
                                    .child(self.status.clone()),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .left(px(47.0))
                                    .bottom(px(20.0))
                                    .text_size(px(10.5))
                                    .text_color(colour(INK_FAINT, 0.8))
                                    .child("Developed by Chace Berry"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(ART_W))
                            .flex_none()
                            .h_full()
                            .bg(rgb(SURFACE_2))
                            .border_l_1()
                            .border_color(rgb(LINE))
                            .child(
                                canvas(
                                    |_, _, _| {},
                                    move |bounds, _, window, _| {
                                        let ox: f32 = bounds.origin.x.into();
                                        let oy: f32 = bounds.origin.y.into();
                                        (art.paint)(ox + art_x, oy + art_y, scale, window);
                                    },
                                )
                                .size_full(),
                            ),
                    ),
            )
    }
}

/// The product's short name as the splash sets it: capitals, a space between
/// letters and three between words. "Open Sheets" is "O P E N   S H E E T S".
fn spaced(short: &str) -> String {
    short
        .split_whitespace()
        .map(|word| word.to_uppercase().chars().map(String::from).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("   ")
}

/// The window's application id: the slug without its "open", then
/// "launcher", so alterion-open-sheets launches as alterion-sheets-launcher.
fn app_id() -> String {
    format!("{}-launcher", crate::identity::get().slug.replace("-open-", "-"))
}

/// Put the splash up and see the editor started, updated first if there is
/// an update. `open_arg`, a path handed to the launcher, goes on to the
/// editor unchanged.
pub fn run(open_arg: Option<String>) {
    run_as(open_arg, &app_id());
}

/// [`run`], with the window's application id given rather than worked out
/// from the slug: for an application whose launcher shipped under an id of
/// its own, which desktop rules and window manager settings already name.
pub fn run_as(open_arg: Option<String>, app_id: &str) {
    let app_id = app_id.to_string();
    application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(W), px(H)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: None,
                kind: WindowKind::Floating,
                is_movable: true,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                window_decorations: Some(WindowDecorations::Client),
                app_id: Some(app_id),
                ..Default::default()
            },
            move |_, cx| cx.new(|cx| Launcher::new(open_arg, cx)),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_name_is_spaced_out_as_the_splash_draws_it() {
        assert_eq!(spaced("Open Sheets"), "O P E N   S H E E T S");
        assert_eq!(spaced("Open Docs"), "O P E N   D O C S");
    }

    #[test]
    fn the_launcher_window_is_named_after_the_application() {
        assert_eq!(app_id(), "alterion-test-launcher");
    }
}
