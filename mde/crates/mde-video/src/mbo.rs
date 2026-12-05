//! The MBO (Mackes Box Office) house channel for the Live TV guide: classic commercials and transitions, back to back, all day.
//! It is a channel like the others in the guide; the stream is the local library, so there is nothing to fetch.

use crate::fastchannels::Snapshot;
use crate::pluto::{Channel, Program};

pub const ID: &str = "mbo:classic";
pub const TAG: &str = "MBO";
/// The address a tuned channel resolves to; the window recognises it and plays the library.
pub const STREAM: &str = "mbo://classic";
pub const NUMBER: u32 = 7000;
const BLOCK_SECS: i64 = 1800;

pub fn is_mbo(channel_id: &str) -> bool {
    channel_id.starts_with("mbo:")
}

/// The channel and a day of half-hour "programmes" starting at the last half hour before `now`.
pub fn snapshot(now: i64) -> Snapshot {
    let start = now - now.rem_euclid(BLOCK_SECS) - BLOCK_SECS;
    let mut snap = Snapshot::default();
    snap.channels.push(Channel {
        id: ID.into(),
        name: "MBO Classic Commercials".into(),
        number: NUMBER,
        slug: STREAM.into(),
        summary: "Vintage commercials, idents and bumpers, all day.".into(),
        category_ids: vec![],
        logo_url: None,
        featured: false,
        stitched: true,
    });
    let blocks = (0..50)
        .map(|i| Program {
            title: "Classic Commercials".into(),
            description: "A run of vintage commercials from the Prelinger Archives with MBO idents, bumpers and interstitials.".into(),
            start: start + i * BLOCK_SECS,
            stop: start + (i + 1) * BLOCK_SECS,
            ..Default::default()
        })
        .collect();
    snap.guide.insert(ID.into(), blocks);
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_channel_has_a_fixed_number_a_stream_and_a_day_of_half_hour_blocks_around_now() {
        let now = 1_800_000_000 + 600;
        let s = snapshot(now);
        assert_eq!((s.channels.len(), s.channels[0].number, s.channels[0].slug.as_str(), s.channels[0].stitched), (1, 7000, "mbo://classic", true));
        let g = &s.guide[ID];
        assert!(g.windows(2).all(|w| w[0].stop == w[1].start), "no gaps");
        assert!(g.iter().any(|p| p.start <= now && now < p.stop), "something is on now");
        assert!(g.iter().all(|p| p.stop - p.start == 1800));
        assert!(is_mbo(ID) && !is_mbo("samsung:x"));
    }
}
