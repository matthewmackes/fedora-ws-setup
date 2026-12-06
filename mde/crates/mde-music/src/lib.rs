//! Neighbourhood Music as a library (W1122): the whole app, including the Lean Back screens
//! (`leanback`), so a host (mde-tv) can embed them. `main.rs` is now just the entry point.
// Paths inside this crate name items through `crate::`; the alias keeps `nm::` working too.
extern crate self as nm;

pub mod acquire;
pub mod artimg;
pub mod artwork;
pub mod backend;
pub mod cache;
pub mod control;
pub mod model;
pub mod cached;
pub mod offline;
pub mod mpris;
pub mod performer;
pub mod places;
pub mod player;
pub mod podcasts;
pub mod radio;
pub mod retention;
pub mod sync;
pub mod taste;
pub mod leanback;
pub mod ui;
pub mod unify;
pub mod urlfix;
pub mod ytm;

pub(crate) use mde_media_core::{cast, eq, history};
