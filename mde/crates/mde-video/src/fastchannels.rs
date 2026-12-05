//! Free live channels from several services in one guide. Each provider (Pluto, Samsung TV Plus, Tubi, ...) turns its own
//! feed into the same guide types; this module holds what they share: the snapshot type, how a snapshot is merged into the
//! lineup that is already there, and the tag that says which service a channel came from.

use crate::pluto::{Category, Channel, Program};
use std::collections::HashMap;

/// One provider's lineup, ready for the guide.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub channels: Vec<Channel>,
    pub categories: Vec<Category>,
    pub guide: HashMap<String, Vec<Program>>,
}


/// The service a channel id belongs to, for the tag beside it in the guide.
pub fn source_tag(channel_id: &str) -> &'static str {
    if channel_id.starts_with(crate::samsungtv::ID_PREFIX) {
        crate::samsungtv::TAG
    } else if channel_id.starts_with(crate::tubitv::ID_PREFIX) {
        crate::tubitv::TAG
    } else if crate::mbo::is_mbo(channel_id) {
        crate::mbo::TAG
    } else {
        "Pluto"
    }
}

/// Put a provider's lineup into the lineup that is there already. Samsung numbers move up by one while they collide with a number already taken;
/// categories with the same name as one already there (Movies, Comedy, Kids...) share it, so a filter shows both services together.
pub fn merge_into(channels: &mut Vec<Channel>, categories: &mut Vec<Category>, guide: &mut HashMap<String, Vec<Program>>, sam: Snapshot) {
    let mut taken: std::collections::HashSet<u32> = channels.iter().map(|c| c.number).filter(|n| *n > 0).collect();
    let mut cat_of: HashMap<String, String> = HashMap::new();
    for c in sam.categories {
        let id = categories.iter().find(|e| e.name.eq_ignore_ascii_case(&c.name)).map(|e| e.id.clone()).unwrap_or_else(|| {
            categories.push(c.clone());
            c.id.clone()
        });
        cat_of.insert(c.id, id);
    }
    for mut ch in sam.channels {
        while ch.number > 0 && taken.contains(&ch.number) {
            ch.number += 1;
        }
        taken.insert(ch.number);
        ch.category_ids = ch.category_ids.iter().map(|id| cat_of.get(id).cloned().unwrap_or_else(|| id.clone())).collect();
        channels.push(ch);
    }
    guide.extend(sam.guide);
}

