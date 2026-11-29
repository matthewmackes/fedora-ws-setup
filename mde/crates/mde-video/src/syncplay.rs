//! SyncPlay watch-together (W765) and remote control from other Jellyfin clients (W764 second half).
//! Messages arrive over the server socket ([`crate::ws`]); the UI applies the [`Action`]s they produce.

use anyhow::Result;
use mde_media_core::jellyfin::Client;
use serde_json::{json, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
}

pub fn parse_groups(v: &Value) -> Vec<Group> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|g| {
                    Some(Group {
                        id: g["GroupId"].as_str()?.to_string(),
                        name: g["GroupName"].as_str().unwrap_or("Group").to_string(),
                        members: g["Participants"].as_array().map(|p| p.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn list(c: &Client) -> Result<Vec<Group>> {
    Ok(parse_groups(&c.get("/SyncPlay/List")?))
}

pub fn create(c: &Client, name: &str) -> Result<()> {
    c.post_json("/SyncPlay/New", json!({ "GroupName": name })).map(|_| ())
}

pub fn join(c: &Client, group_id: &str) -> Result<()> {
    c.post_json("/SyncPlay/Join", json!({ "GroupId": group_id })).map(|_| ())
}

pub fn leave(c: &Client) -> Result<()> {
    c.post_empty("/SyncPlay/Leave")
}

/// Start `item_id` for the whole group.
pub fn set_queue(c: &Client, item_id: &str, start_secs: f64) -> Result<()> {
    c.post_json("/SyncPlay/SetNewQueue", json!({ "PlayingQueue": [item_id], "PlayingItemPosition": 0, "StartPositionTicks": ticks(start_secs) })).map(|_| ())
}

pub fn request_pause(c: &Client) -> Result<()> {
    c.post_empty("/SyncPlay/Pause")
}

pub fn request_unpause(c: &Client) -> Result<()> {
    c.post_empty("/SyncPlay/Unpause")
}

pub fn request_seek(c: &Client, secs: f64) -> Result<()> {
    c.post_json("/SyncPlay/Seek", json!({ "PositionTicks": ticks(secs) })).map(|_| ())
}

/// Tell the group this client has buffered and is ready at `secs`.
pub fn ready(c: &Client, secs: f64, playing: bool, playlist_item_id: &str) -> Result<()> {
    c.post_json("/SyncPlay/Ready", json!({ "When": chrono::Utc::now().to_rfc3339(), "PositionTicks": ticks(secs), "IsPlaying": playing, "PlaylistItemId": playlist_item_id })).map(|_| ())
}

pub fn ticks(secs: f64) -> i64 {
    (secs.max(0.0) * 10_000_000.0) as i64
}

pub fn secs(ticks: i64) -> f64 {
    ticks as f64 / 10_000_000.0
}

/// What the player should do in response to a server message.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Another client asked us to play an item (cast to us), optionally from a position.
    PlayItem { item_id: String, start_secs: f64 },
    Pause,
    Unpause,
    Seek(f64),
    Stop,
    /// SyncPlay: pause and go to `position`.
    GroupPause { position: f64 },
    /// SyncPlay: play from `position`, starting at the instant `at` (unix seconds, server clock).
    GroupUnpause { position: f64, at: f64 },
    GroupSeek { position: f64 },
    GroupStop,
    /// SyncPlay: the group's queue changed; start this item at this position.
    GroupPlay { item_id: String, playlist_item_id: String, position: f64, playing: bool },
    /// Joined or left a group.
    GroupJoined { name: String },
    GroupLeft,
}

fn parse_time(s: &str) -> Option<f64> {
    chrono::DateTime::parse_from_rfc3339(s).ok().map(|d| d.timestamp_millis() as f64 / 1000.0)
}

/// Turn one socket message into an action, or `None` when it is not for us.
pub fn route(msg: &Value) -> Option<Action> {
    let d = &msg["Data"];
    match msg["MessageType"].as_str()? {
        "Play" if d["PlayCommand"].as_str().unwrap_or("PlayNow") == "PlayNow" => Some(Action::PlayItem { item_id: d["ItemIds"][0].as_str()?.to_string(), start_secs: secs(d["StartPositionTicks"].as_i64().unwrap_or(0)) }),
        "Playstate" => match d["Command"].as_str()? {
            "Pause" => Some(Action::Pause),
            "Unpause" | "PlayPause" => Some(Action::Unpause),
            "Seek" => Some(Action::Seek(secs(d["SeekPositionTicks"].as_i64().unwrap_or(0)))),
            "Stop" => Some(Action::Stop),
            _ => None,
        },
        "SyncPlayCommand" => {
            let position = secs(d["PositionTicks"].as_i64().unwrap_or(0));
            match d["Command"].as_str()? {
                "Pause" => Some(Action::GroupPause { position }),
                "Unpause" => Some(Action::GroupUnpause { position, at: parse_time(d["When"].as_str().unwrap_or(""))? }),
                "Seek" => Some(Action::GroupSeek { position }),
                "Stop" => Some(Action::GroupStop),
                _ => None,
            }
        }
        "SyncPlayGroupUpdate" => match d["Type"].as_str()? {
            "GroupJoined" => Some(Action::GroupJoined { name: d["Data"]["GroupName"].as_str().unwrap_or("group").to_string() }),
            "GroupLeft" | "NotInGroup" => Some(Action::GroupLeft),
            "PlayQueue" => {
                let q = &d["Data"];
                let idx = q["PlayingItemIndex"].as_u64()? as usize;
                Some(Action::GroupPlay { item_id: q["Playlist"][idx]["ItemId"].as_str()?.to_string(), playlist_item_id: q["Playlist"][idx]["PlaylistItemId"].as_str().unwrap_or("").to_string(), position: secs(q["StartPositionTicks"].as_i64().unwrap_or(0)), playing: q["IsPlaying"].as_bool().unwrap_or(false) })
            }
            _ => None,
        },
        _ => None,
    }
}

/// How to bring a drifting client back in line with the group.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Correction {
    None,
    /// Briefly play at this speed (1.05 = 5 % faster) to catch up or slow down.
    Rate(f64),
    /// Too far off to nudge: jump to this position.
    Seek(f64),
}

/// `offset` = our position minus where the group says we should be (seconds; positive = ahead).
pub fn correction(offset: f64, group_position: f64) -> Correction {
    let a = offset.abs();
    if a < 0.15 {
        Correction::None
    } else if a < 1.0 {
        Correction::Rate(if offset > 0.0 { 0.95 } else { 1.05 })
    } else {
        Correction::Seek(group_position)
    }
}

/// Seconds to wait before an `Unpause` that should start at server time `at`, given our estimate of how far
/// our clock is ahead of the server's (`clock_skew`, usually 0). Never negative.
pub fn start_delay(at: f64, now: f64, clock_skew: f64) -> f64 {
    (at - (now - clock_skew)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_parse_and_socket_messages_become_actions() {
        // Merged from `groups_parse` and `socket_messages_become_actions`; each runs in its own closure.
        (|| {
        let v = json!([{"GroupId":"g1","GroupName":"Movie night","Participants":["ann","bob"],"State":"Idle"},{"GroupName":"no id"}]);
        let g = parse_groups(&v);
        assert_eq!(g, vec![Group { id: "g1".into(), name: "Movie night".into(), members: vec!["ann".into(), "bob".into()] }]);
        assert!(parse_groups(&json!({})).is_empty());
    })();
        (|| {
        let play = json!({"MessageType":"Play","Data":{"PlayCommand":"PlayNow","ItemIds":["abc"],"StartPositionTicks":300000000}});
        assert_eq!(route(&play), Some(Action::PlayItem { item_id: "abc".into(), start_secs: 30.0 }));
        assert_eq!(route(&json!({"MessageType":"Play","Data":{"PlayCommand":"PlayNext","ItemIds":["abc"]}})), None, "queue-only plays are ignored");
        for (cmd, want) in [("Pause", Action::Pause), ("Unpause", Action::Unpause), ("PlayPause", Action::Unpause), ("Stop", Action::Stop)] {
            assert_eq!(route(&json!({"MessageType":"Playstate","Data":{"Command":cmd}})), Some(want), "{cmd}");
        }
        assert_eq!(route(&json!({"MessageType":"Playstate","Data":{"Command":"Seek","SeekPositionTicks":600000000}})), Some(Action::Seek(60.0)));
        assert_eq!(route(&json!({"MessageType":"Playstate","Data":{"Command":"NextTrack"}})), None);
        assert_eq!(route(&json!({"MessageType":"KeepAlive"})), None);
        assert_eq!(route(&json!({"Data":{}})), None);
    })();
    }

    #[test]
    fn syncplay_commands_and_group_updates_become_actions_and_drift_is_nudged_when_small_and_jumped_when_large() {
        // Merged from `syncplay_commands_and_group_updates_become_actions` and `drift_is_nudged_when_small_and_jumped_when_large`; each runs in its own closure.
        (|| {
        let un = json!({"MessageType":"SyncPlayCommand","Data":{"Command":"Unpause","When":"2026-12-01T20:00:05.500Z","PositionTicks":100000000,"GroupId":"g"}});
        match route(&un) {
            Some(Action::GroupUnpause { position, at }) => {
                assert_eq!(position, 10.0);
                assert!((at - 1_796_155_205.5).abs() < 1.0, "{at}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(route(&json!({"MessageType":"SyncPlayCommand","Data":{"Command":"Pause","PositionTicks":50000000}})), Some(Action::GroupPause { position: 5.0 }));
        assert_eq!(route(&json!({"MessageType":"SyncPlayCommand","Data":{"Command":"Unpause","PositionTicks":0}})), None, "an unpause with no start time cannot be scheduled");
        let q = json!({"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"PlayQueue","Data":{"Playlist":[{"ItemId":"a","PlaylistItemId":"pl-a"},{"ItemId":"b","PlaylistItemId":"pl-b"}],"PlayingItemIndex":1,"StartPositionTicks":20000000,"IsPlaying":true}}});
        assert_eq!(route(&q), Some(Action::GroupPlay { item_id: "b".into(), playlist_item_id: "pl-b".into(), position: 2.0, playing: true }));
        assert_eq!(route(&json!({"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"GroupJoined","Data":{"GroupName":"Night"}}})), Some(Action::GroupJoined { name: "Night".into() }));
        assert_eq!(route(&json!({"MessageType":"SyncPlayGroupUpdate","Data":{"Type":"NotInGroup"}})), Some(Action::GroupLeft));
    })();
        (|| {
        assert_eq!(correction(0.05, 100.0), Correction::None);
        assert_eq!(correction(-0.4, 100.0), Correction::Rate(1.05), "behind: speed up");
        assert_eq!(correction(0.4, 100.0), Correction::Rate(0.95), "ahead: slow down");
        assert_eq!(correction(2.5, 100.0), Correction::Seek(100.0));
        assert_eq!(correction(-30.0, 55.0), Correction::Seek(55.0));
    })();
    }

    #[test]
    fn the_start_delay_accounts_for_clock_skew_and_is_never_negative() {
        assert_eq!(start_delay(110.0, 100.0, 0.0), 10.0);
        assert_eq!(start_delay(110.0, 100.0, 2.0), 12.0, "our clock runs 2 s ahead, so the server instant is later by our reckoning");
        assert_eq!(start_delay(90.0, 100.0, 0.0), 0.0, "already past: start now");
        assert_eq!((ticks(1.5), secs(15_000_000)), (15_000_000, 1.5));
    }
}
