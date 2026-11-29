//! Lyrics that follow playback (W871). Servers hand back either plain text or LRC (`[mm:ss.xx]`
//! lines); LRC is followed by position, plain text is just shown.

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShownLine {
    pub text: String,
    pub current: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Lyrics {
    lines: Vec<Line>,
    synced: bool,
    /// Timings were guessed from the track length (plain text from the server).
    estimated: bool,
}

/// `[mm:ss]`, `[mm:ss.x]`, `[mm:ss.xx]`, `[mm:ss.xxx]` or `[mm:ss:xx]` to milliseconds.
fn parse_stamp(tag: &str) -> Option<u64> {
    let (m, rest) = tag.split_once(':')?;
    let m: u64 = m.trim().parse().ok()?;
    let rest = rest.replace(':', ".");
    let (s, frac) = rest.split_once('.').unwrap_or((rest.as_str(), ""));
    let s: u64 = s.trim().parse().ok()?;
    let ms = if frac.is_empty() {
        0
    } else {
        let digits: String = frac.chars().take(3).collect();
        let v: u64 = digits.parse().ok()?;
        v * 10u64.pow(3 - digits.len() as u32)
    };
    Some((m * 60 + s) * 1000 + ms)
}

impl Lyrics {
    pub fn parse(raw: &str) -> Self {
        let mut offset: i64 = 0;
        let mut lines: Vec<Line> = Vec::new();
        let mut plain: Vec<String> = Vec::new();
        for raw_line in raw.lines() {
            let mut rest = raw_line.trim();
            let mut stamps: Vec<u64> = Vec::new();
            while let Some(r) = rest.strip_prefix('[') {
                let Some(end) = r.find(']') else { break };
                let tag = &r[..end];
                if let Some(v) = tag.strip_prefix("offset:") {
                    offset = v.trim().parse().unwrap_or(0);
                    rest = "";
                    break;
                }
                match parse_stamp(tag) {
                    Some(ms) => stamps.push(ms),
                    // Metadata such as [ar:Artist]: drop the whole line.
                    None if tag.contains(':') => {
                        rest = "";
                        stamps.clear();
                        break;
                    }
                    None => break,
                }
                rest = r[end + 1..].trim_start();
            }
            if stamps.is_empty() {
                if !rest.is_empty() {
                    plain.push(rest.to_string());
                }
            } else {
                for ms in stamps {
                    lines.push(Line { ms, text: rest.trim().to_string() });
                }
            }
        }
        if lines.is_empty() {
            return Self { lines: plain.into_iter().map(|text| Line { ms: 0, text }).collect(), synced: false, estimated: false };
        }
        for l in &mut lines {
            l.ms = (l.ms as i64 - offset).max(0) as u64;
        }
        lines.sort_by_key(|l| l.ms);
        Self { lines, synced: true, estimated: false }
    }

    /// Plain text only: guess when each line is sung by spreading the lines over the track in
    /// proportion to their length, after a short intro and before a short outro (at most 12 s
    /// each, 8 % of a short track). Real LRC is never touched. Safe to call again when the
    /// duration changes.
    pub fn estimate(&mut self, duration_ms: u64) {
        if (self.synced && !self.estimated) || self.lines.is_empty() || duration_ms < 10_000 {
            return;
        }
        let pad = (duration_ms / 12).min(12_000);
        let span = duration_ms.saturating_sub(2 * pad);
        let weights: Vec<u64> = self.lines.iter().map(|l| l.text.chars().count().max(8) as u64).collect();
        let total: u64 = weights.iter().sum();
        let mut acc = 0u64;
        for (l, w) in self.lines.iter_mut().zip(weights) {
            l.ms = pad + span * acc / total;
            acc += w;
        }
        self.synced = true;
        self.estimated = true;
    }

    /// The timings come from `estimate`, not the server.
    pub fn is_estimated(&self) -> bool {
        self.estimated
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn is_synced(&self) -> bool {
        self.synced
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    /// The line being sung at `pos_ms`: the last one whose time has come. `None` before the first
    /// line, or for plain text.
    pub fn current(&self, pos_ms: u64) -> Option<usize> {
        if !self.synced {
            return None;
        }
        self.lines.iter().rposition(|l| l.ms <= pos_ms)
    }

    /// `before` lines, the current one and `after` lines. Plain text shows its first lines.
    pub fn window(&self, pos_ms: u64, before: usize, after: usize) -> Vec<ShownLine> {
        let show = |range: std::ops::Range<usize>, cur: Option<usize>| -> Vec<ShownLine> {
            range.map(|i| ShownLine { text: self.lines[i].text.clone(), current: Some(i) == cur }).collect()
        };
        if self.lines.is_empty() {
            return vec![];
        }
        if !self.synced {
            return show(0..self.lines.len().min(before + after + 1), None);
        }
        match self.current(pos_ms) {
            Some(c) => show(c.saturating_sub(before)..(c + after + 1).min(self.lines.len()), Some(c)),
            // Before the first line: show what is coming.
            None => show(0..self.lines.len().min(after + 1), None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LRC: &str = "[ar:Someone]\n[ti:Song]\n[00:01.50]first\n[00:05.00]second\n[00:09.25]third\n";

    #[test]
    fn parses_lrc_and_drops_metadata_and_follows_the_play_and_plain_text_is_shown_but_not_followed_and_plain_lyr() {
        // Merged from `parses_lrc_and_drops_metadata_and_follows_the_playback_position` and `plain_text_is_shown_but_not_followed_and_plain_lyrics_are_followed_by_an_estimate_and_marked`; each runs in its own closure.
        (|| {
        // Merged from `parses_lrc_and_drops_metadata` and `follows_the_playback_position`; each runs in its own closure.
        (|| {
        let l = Lyrics::parse(LRC);
        assert!(l.is_synced());
        assert_eq!(l.len(), 3);
        assert_eq!(l.current(1_500), Some(0));
    })();
        (|| {
        let l = Lyrics::parse(LRC);
        assert_eq!(l.current(0), None, "before the first line");
        assert_eq!(l.current(4_999), Some(0));
        assert_eq!(l.current(5_000), Some(1));
        assert_eq!(l.current(60_000), Some(2));
        let w = l.window(5_100, 1, 1);
        assert_eq!(w.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["first", "second", "third"]);
        assert!(w[1].current && !w[0].current);
    })();
    })();
        (|| {
        // Merged from `plain_text_is_shown_but_not_followed` and `plain_lyrics_are_followed_by_an_estimate_and_marked`; each runs in its own closure.
        (|| {
        let l = Lyrics::parse("one\ntwo\n\nthree");
        assert!(!l.is_synced());
        assert_eq!(l.len(), 3);
        assert_eq!(l.current(10_000), None);
        assert_eq!(l.window(10_000, 1, 1).len(), 3);
    })();
        (|| {
        let mut l = Lyrics::parse("one one one\ntwo two two\nthree three\nfour four four");
        l.estimate(240_000);
        assert!(l.is_synced() && l.is_estimated());
        assert_eq!(l.current(5_000), None, "intro before the first line");
        assert_eq!(l.current(12_000), Some(0));
        assert!(l.current(120_000).unwrap() >= 1);
        assert_eq!(l.current(239_000), Some(3), "the last line is reached before the end");
        let mut prev = 0;
        for i in 0..4 {
            assert!(l.lines[i].ms >= prev);
            prev = l.lines[i].ms;
        }
        l.estimate(120_000);
        assert_eq!(l.current(120_000), Some(3), "re-estimate when the duration changes");
    })();
    })();
    }

    #[test]
    fn estimate_leaves_real_lrc_and_unknown_lengths_alone_and_empty_and_junk_do_not_panic() {
        // Merged from `estimate_leaves_real_lrc_and_unknown_lengths_alone_and_several_stamps_and_offsets` and `empty_and_junk_do_not_panic`; each runs in its own closure.
        (|| {
        // Merged from `estimate_leaves_real_lrc_and_unknown_lengths_alone` and `several_stamps_and_offsets`; each runs in its own closure.
        (|| {
        let mut l = Lyrics::parse(LRC);
        l.estimate(240_000);
        assert!(!l.is_estimated());
        assert_eq!(l.current(5_000), Some(1));
        let mut p = Lyrics::parse("a\nb");
        p.estimate(0);
        assert!(!p.is_synced() && !p.is_estimated());
    })();
        (|| {
        let l = Lyrics::parse("[offset:500]\n[00:10.00][00:20.00]chorus\n[00:15.000]verse");
        assert_eq!(l.current(9_400), None);
        assert_eq!(l.current(9_500), Some(0));
        assert_eq!(l.window(15_000, 5, 5).iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["chorus", "verse", "chorus"]);
    })();
    })();
        (|| {
        assert!(Lyrics::parse("").is_empty());
        assert!(Lyrics::parse("[").window(0, 1, 1).len() <= 1);
        assert_eq!(Lyrics::parse("[Chorus] hello").len(), 1);
        assert_eq!(Lyrics::parse("[xx:yy]hello").len(), 0, "unknown metadata tags are dropped");
    })();
    }
}
