//! Plays a video file in a window with the default control bar.
//!
//! `cargo run -p alterion-video --example play -- path/to/clip.mp4`

use std::path::PathBuf;

use alterion_video::{ObjectFit, PlayerEvent, VideoPlayer, video_controls, video_surface};
use gpui::{
    App, AppContext, Bounds, Context, Entity, IntoElement, ParentElement, Render, Styled, Window,
    WindowBounds, WindowOptions, div, px, rgb, size,
};

struct Demo {
    player: Entity<VideoPlayer>,
}

impl Render for Demo {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(12.0))
            .bg(rgb(0x0d0f10))
            .child(
                video_surface(&self.player)
                    .fit(ObjectFit::Contain)
                    .corner_radius(px(8.0))
                    .letterbox(rgb(0x000000))
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full(),
            )
            .child(video_controls(&self.player))
    }
}

fn main() {
    let Some(path) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: play <video file>");
        std::process::exit(2);
    };
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(960.0), px(600.0)), cx);
        let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        let opened = cx.open_window(options, |_, cx| {
            let player = cx.new(|cx| {
                let mut player = VideoPlayer::new(cx);
                player.open(path, cx);
                player.play(cx);
                player
            });
            cx.subscribe(&player, |_, event: &PlayerEvent, _| match event {
                PlayerEvent::Error(error) | PlayerEvent::AudioUnavailable(error) => eprintln!("{error}"),
                _ => {}
            })
            .detach();
            cx.new(|_| Demo { player })
        });
        // A window that cannot open leaves nothing to show, so say why and
        // end rather than idling invisibly.
        cx.spawn(async move |cx| {
            if let Err(error) = opened.await {
                eprintln!("could not open a window: {error:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
        cx.activate(true);
    });
}
