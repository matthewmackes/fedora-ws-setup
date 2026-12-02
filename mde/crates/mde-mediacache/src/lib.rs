//! The MDE TV media cache (W1180+). The decisions live here as pure functions so they are tested without a disk,
//! a clock or a server: what to keep ([`policy`]), what to throw away when the disk fills ([`evict`]) and when
//! downloads may run ([`sched`]). The daemon, the SQLite index and the downloader are built on top of these.
//!
//! Rule R-T3: the cache only reads from servers. Rule R-T4: it lives in its own Btrfs subvolume and is never part
//! of a snapshot. See `mde/crates/EPIC-MDE-TV.md` section I.

pub mod api;
pub mod dbus;
pub mod evict;
pub mod fetch;
pub mod index;
pub mod policy;
pub mod resolve;
pub mod sched;
pub mod smart;

pub const GIB: u64 = 1024 * 1024 * 1024;
