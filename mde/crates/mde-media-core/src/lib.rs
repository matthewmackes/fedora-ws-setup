//! Shared, UI-free media plumbing for Neighbourhood Music and Neighbourhood Video.
//! No GTK / cairo here: keep it that way (see WORKLIST W700).
pub mod cache;
pub mod cast;
pub mod control;
#[cfg(feature = "gst")]
pub mod eq;
pub mod history;
pub mod imaging;
pub mod jellyfin;
#[cfg(feature = "mpris")]
pub mod mpris;
pub mod model;
pub mod ytdlp;
