//! The gpui side: the player entity, the element that paints it, and the
//! default control bar.

mod controls;
mod player;
mod surface;

pub use controls::{ControlBarStyle, VideoControls, video_controls};
pub use player::VideoPlayer;
pub use surface::{VideoSurface, video_surface};
