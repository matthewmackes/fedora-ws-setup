//! In-process [`leanback::app::LeanbackApp`] adapters for Video, Music, and WNY (one PID on the settop).

mod music;
mod video;
mod wny;

pub use music::MusicApp;
pub use video::VideoApp;
pub use wny::WnyApp;
