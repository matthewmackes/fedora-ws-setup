//! Shared, UI-free media plumbing for Neighbourhood Music and Neighbourhood Video.
//! No GTK / cairo here: keep it that way (see WORKLIST W700).
pub mod arr;
pub mod cache;
pub mod cachejobs;
pub mod tvmaze;
pub mod tmdb;
pub mod hlsrec;
pub mod hlsring;
pub mod metastore;
pub mod tagwrite;
pub mod cast;
pub mod control;
#[cfg(feature = "gst")]
pub mod eq;
pub mod history;
pub mod imaging;
pub mod libmatch;
pub mod stationart;
pub mod jellyfin;
pub mod jellyfin_replay;
#[cfg(feature = "mpris")]
pub mod mpris;
pub mod outbox;
pub mod model;
pub mod ytdlp;
