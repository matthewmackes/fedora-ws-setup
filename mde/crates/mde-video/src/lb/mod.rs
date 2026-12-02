//! Lean Back for Video (epic W830-W899, track D): the headless models behind the 10-foot UI.
//!
//! Everything here is pure Rust (rule R5): screens turn a `leanback::Action` into `Effect`s and the
//! GTK view in `ui/lb.rs` only draws them and carries the effects out. That keeps every flow
//! testable in `cargo test` through `leanback::testkit::Harness` with no display.

pub mod bookmarks;
pub mod guide_src;
pub mod hints;
pub mod home;
pub mod input;
pub mod launch;
pub mod mode;
pub mod options;
pub mod phone;
pub mod playback;
pub mod quality;
pub mod search;
pub mod still;
pub mod volume_glue;
pub mod yt_screen;
