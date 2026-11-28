//! Web metadata for the guide (track B, W846-W849, W885).
//!
//! Headless and GTK-free. Pieces:
//! * [`resolver`]: TVmaze first, then Wikipedia, with a strict match-confidence threshold (W846).
//! * [`cache`]: disk cache with hit/miss TTLs, a size cap and LRU eviction (W847).
//! * [`art`]: artwork download/cache helpers and the downscale-size function (W848).
//! * [`enrich`]: `enrich_programmes`, which fills gaps without overwriting provider data (W849).
//!
//! Privacy (R8): the only inputs that reach a request are a title, a year and a kind. See
//! [`resolver::Query`], the single type the URL builders accept.

pub mod art;
pub mod cache;
pub mod enrich;
pub mod http;
pub mod resolver;

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod testutil;

pub use art::{fit_size, ArtLoader};
pub use cache::{Clock, DiskCache, SystemClock};
pub use enrich::{enrich_programmes, CachedResolver, Lookup};
pub use http::{Http, HttpError, UreqHttp};
pub use resolver::{Kind, Meta, Query, Resolver, Source};
