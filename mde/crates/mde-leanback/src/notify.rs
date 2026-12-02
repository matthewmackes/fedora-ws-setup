//! Notifications (W1147): "update ready", "disk almost full", "server offline", with a badge on the status strip.
//! A notice has a `key` so the same condition never piles up: posting the same key again refreshes it instead of
//! adding a row, and `resolve(key)` removes it when the condition clears (the server came back). Newest first,
//! capped, with a read state for the badge. Pure: time is passed in.

pub const CAP: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Info,
    Update,
    DiskFull,
    ServerOffline,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub id: u32,
    pub key: String,
    pub kind: Kind,
    pub text: String,
    pub at_ms: u64,
    pub read: bool,
}

#[derive(Debug, Default)]
pub struct Notifications {
    items: Vec<Notice>,
    next_id: u32,
}

impl Notifications {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a notice, or refresh the one with this key. A changed text makes it unread again; the same text keeps
    /// its read state. Returns the notice id.
    pub fn post(&mut self, key: &str, kind: Kind, text: &str, now_ms: u64) -> u32 {
        if let Some(i) = self.items.iter().position(|n| n.key == key) {
            let mut n = self.items.remove(i);
            if n.text != text {
                n.read = false;
            }
            n.kind = kind;
            n.text = text.to_string();
            n.at_ms = now_ms;
            let id = n.id;
            self.items.insert(0, n);
            return id;
        }
        self.next_id += 1;
        self.items.insert(0, Notice { id: self.next_id, key: key.to_string(), kind, text: text.to_string(), at_ms: now_ms, read: false });
        self.items.truncate(CAP);
        self.next_id
    }

    /// The condition cleared: drop the notice with this key. True when there was one.
    pub fn resolve(&mut self, key: &str) -> bool {
        let before = self.items.len();
        self.items.retain(|n| n.key != key);
        self.items.len() != before
    }

    pub fn dismiss(&mut self, id: u32) -> bool {
        let before = self.items.len();
        self.items.retain(|n| n.id != id);
        self.items.len() != before
    }

    pub fn mark_all_read(&mut self) {
        self.items.iter_mut().for_each(|n| n.read = true);
    }

    pub fn list(&self) -> &[Notice] {
        &self.items
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|n| !n.read).count()
    }

    /// The badge text: none when nothing is unread, the count up to 9, then `9+`.
    pub fn badge(&self) -> Option<String> {
        match self.unread() {
            0 => None,
            n if n > 9 => Some("9+".into()),
            n => Some(n.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_and_the_badge_counts_unread() {
        let mut n = Notifications::new();
        assert_eq!(n.badge(), None);
        n.post("update", Kind::Update, "Update ready", 1);
        n.post("disk", Kind::DiskFull, "Disk 95 % full", 2);
        assert_eq!(n.list().iter().map(|x| x.key.as_str()).collect::<Vec<_>>(), ["disk", "update"]);
        assert_eq!((n.unread(), n.badge().as_deref()), (2, Some("2")));
        n.mark_all_read();
        assert_eq!((n.unread(), n.badge()), (0, None));
        assert_eq!(n.list().len(), 2, "read notices stay in the list");
    }

    #[test]
    fn the_same_key_refreshes_instead_of_piling_up() {
        let mut n = Notifications::new();
        let a = n.post("srv", Kind::ServerOffline, "Server offline", 1);
        n.post("other", Kind::Info, "Hello", 2);
        let b = n.post("srv", Kind::ServerOffline, "Server offline", 3);
        assert_eq!(a, b, "same notice");
        assert_eq!(n.list().len(), 2);
        assert_eq!((n.list()[0].key.as_str(), n.list()[0].at_ms), ("srv", 3), "moved to the top with a new time");
    }

    #[test]
    fn a_changed_text_is_unread_again_but_the_same_text_keeps_its_state() {
        let mut n = Notifications::new();
        n.post("disk", Kind::DiskFull, "Disk 90 % full", 1);
        n.mark_all_read();
        n.post("disk", Kind::DiskFull, "Disk 90 % full", 2);
        assert_eq!(n.unread(), 0, "nothing new to say");
        n.post("disk", Kind::DiskFull, "Disk 97 % full", 3);
        assert_eq!(n.unread(), 1);
    }

    #[test]
    fn resolve_and_dismiss_remove_and_report() {
        let mut n = Notifications::new();
        let id = n.post("a", Kind::Info, "A", 1);
        n.post("b", Kind::Info, "B", 2);
        assert!(n.resolve("a") && !n.resolve("a"));
        assert!(!n.dismiss(id), "already gone");
        let b = n.list()[0].id;
        assert!(n.dismiss(b));
        assert!(n.list().is_empty());
    }

    #[test]
    fn the_badge_caps_at_nine_plus_and_the_list_at_fifty() {
        let mut n = Notifications::new();
        for i in 0..12 {
            n.post(&format!("k{i}"), Kind::Info, "x", i);
        }
        assert_eq!(n.badge().as_deref(), Some("9+"));
        for i in 0..80 {
            n.post(&format!("m{i}"), Kind::Info, "y", 100 + i);
        }
        assert_eq!(n.list().len(), CAP);
        assert_eq!(n.list()[0].key, "m79", "the newest survive");
    }
}
