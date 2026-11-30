//! Editing the play queue from Lean Back (W1011): move a row up or down, remove a row, keep the playing track playing.
//! Pure functions over the queue and the playing index; the host applies the result with `Player::set_queue`, which changes
//! the queue without restarting playback.

/// Move the row `from` to position `to`. Returns the new queue and the new index of the track that is playing.
pub fn move_item<T: Clone>(queue: &[T], index: usize, from: usize, to: usize) -> Option<(Vec<T>, usize)> {
    if from >= queue.len() || to >= queue.len() || from == to {
        return None;
    }
    let mut q = queue.to_vec();
    let item = q.remove(from);
    q.insert(to, item);
    let new_index = if from == index {
        to
    } else if from < index && to >= index {
        index - 1
    } else if from > index && to <= index {
        index + 1
    } else {
        index
    };
    Some((q, new_index))
}

/// Remove the row `at`. The playing track cannot be removed (it would stop the music): that returns `None`.
pub fn remove_item<T: Clone>(queue: &[T], index: usize, at: usize) -> Option<(Vec<T>, usize)> {
    if at >= queue.len() || at == index {
        return None;
    }
    let mut q = queue.to_vec();
    q.remove(at);
    Some((q, if at < index { index - 1 } else { index }))
}

/// Everything except the playing track goes (the current one keeps playing as a queue of one).
pub fn clear_others<T: Clone>(queue: &[T], index: usize) -> (Vec<T>, usize) {
    match queue.get(index) {
        Some(t) => (vec![t.clone()], 0),
        None => (vec![], 0),
    }
}

/// A playlist name that needs no typing: "Lean Back queue 2026-11-29 21:45".
pub fn playlist_name(now: chrono::DateTime<chrono::Local>) -> String {
    format!("Lean Back queue {}", now.format("%Y-%m-%d %H:%M"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q() -> Vec<&'static str> {
        vec!["a", "b", "c", "d", "e"]
    }

    #[test]
    fn moving_a_row_keeps_the_playing_track_playing_wherever_it_ends_up() {
        // Playing "c" (index 2).
        let (nq, i) = move_item(&q(), 2, 0, 4).unwrap();
        assert_eq!((nq, i), (vec!["b", "c", "d", "e", "a"], 1), "a row before it moved past it: it shifts down one");
        let (nq, i) = move_item(&q(), 2, 4, 0).unwrap();
        assert_eq!((nq, i), (vec!["e", "a", "b", "c", "d"], 3), "a row after it moved before it: it shifts up one");
        let (nq, i) = move_item(&q(), 2, 2, 0).unwrap();
        assert_eq!((nq, i), (vec!["c", "a", "b", "d", "e"], 0), "moving the playing row itself follows it");
        let (_, i) = move_item(&q(), 2, 0, 1).unwrap();
        assert_eq!(i, 2, "a move that does not cross the playing row leaves its index alone");
        assert!(move_item(&q(), 2, 1, 1).is_none() && move_item(&q(), 2, 9, 0).is_none() && move_item(&q(), 2, 0, 9).is_none());
    }

    #[test]
    fn removing_a_row_shifts_the_playing_index_and_the_playing_row_cannot_be_removed() {
        assert_eq!(remove_item(&q(), 2, 0).unwrap(), (vec!["b", "c", "d", "e"], 1));
        assert_eq!(remove_item(&q(), 2, 4).unwrap(), (vec!["a", "b", "c", "d"], 2));
        assert!(remove_item(&q(), 2, 2).is_none(), "the playing track stays");
        assert!(remove_item(&q(), 2, 7).is_none());
    }

    #[test]
    fn clearing_keeps_only_the_playing_track_and_the_playlist_name_needs_no_typing() {
        assert_eq!(clear_others(&q(), 3), (vec!["d"], 0));
        assert_eq!(clear_others::<&str>(&[], 0), (vec![], 0));
        let t = chrono::TimeZone::with_ymd_and_hms(&chrono::Local, 2026, 11, 29, 21, 45, 0).unwrap();
        assert_eq!(playlist_name(t), "Lean Back queue 2026-11-29 21:45");
    }
}
