//! In-process [`leanback::app::LeanbackApp`] adapters for Video, Music, and WNY (one PID on the settop).

mod album_screen;
pub(crate) mod request_screen;
pub(crate) mod film_screen;
pub(crate) mod series_screen;
mod jf_screen;
mod movie_screen;
mod music;
mod podcasts;
mod video;
mod wny;

pub use music::{step_radio, MusicApp};

/// The route prefix of an album, artist or playlist page.
pub fn album_page_prefix() -> &'static str {
    album_screen::ROUTE_PREFIX
}
pub use video::{toggle_watch_later, toggle_watched, VideoApp};
pub use wny::WnyApp;
