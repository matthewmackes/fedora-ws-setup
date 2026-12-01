//! Fetching for the chyron (W932): public news RSS and public alert feeds, politely. News is polled
//! every 12 minutes and alerts every 2; a source that answers 429 (too many requests) or 403 is left
//! alone for a growing while (30 min, doubling to 2 h) instead of being hammered; one failing source
//! never stops the others. Headline and source only; nothing is stored beyond the running ticker.

use super::chyron::{self, Item};
use std::collections::HashMap;
use std::io::Read;

pub const NEWS_EVERY_SECS: u64 = 12 * 60;
pub const ALERTS_EVERY_SECS: u64 = 2 * 60;
const UA: &str = "neighbourhood-video news";

/// Public feeds, headline use only. Verified answering with curl on 2026-11-28; the Buffalo News and
/// WGRZ may refuse some clients, which back-off handles.
pub const NEWS_FEEDS: [(&str, &str); 7] = [
    ("WIVB", "https://www.wivb.com/feed/"),
    ("WKBW", "https://www.wkbw.com/index.rss"),
    ("WGRZ", "https://www.wgrz.com/feeds/syndication/rss/news/local"),
    ("Buffalo News", "https://buffalonews.com/search/?f=rss&t=article&c=news/local&l=10&s=start_time&sd=desc"),
    ("Buffalo Rising", "https://www.buffalorising.com/feed/"),
    ("NPR", "https://feeds.npr.org/1001/rss.xml"),
    // AP (W1061): the owner confirmed AP's terms for this personal, non-commercial use on 2026-12-01. AP publishes no RSS of its
    // own any more, so this is Google News' feed of apnews.com stories (headlines and links only, for personal use).
    ("AP", "https://news.google.com/rss/search?q=site:apnews.com+when:1d&hl=en-US&gl=US&ceid=US:en"),
];

/// Google News appends the publisher to every headline ("Title - AP News"); the source label already says it.
pub fn strip_publisher(text: &str) -> &str {
    text.strip_suffix(" - AP News").unwrap_or(text)
}

#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// 429 or 403: back off.
    Refused(u16),
    Other(String),
}

/// Per-source back-off: after a refusal wait 30 min, then 60, then 120 (cap); any success clears it.
#[derive(Debug, Default)]
pub struct Backoff {
    until: HashMap<String, u64>,
    strikes: HashMap<String, u32>,
}

impl Backoff {
    pub fn allowed(&self, source: &str, now: u64) -> bool {
        self.until.get(source).map(|t| now >= *t).unwrap_or(true)
    }

    pub fn failed(&mut self, source: &str, err: &FetchError, now: u64) {
        if let FetchError::Refused(_) = err {
            let n = self.strikes.entry(source.to_string()).or_default();
            *n += 1;
            let wait = (30u64 * 60 * 2u64.pow((*n - 1).min(2))).min(2 * 3600);
            self.until.insert(source.to_string(), now + wait);
        }
    }

    pub fn ok(&mut self, source: &str) {
        self.until.remove(source);
        self.strikes.remove(source);
    }
}

fn get(url: &str) -> Result<String, FetchError> {
    match ureq::get(url).set("User-Agent", UA).set("Accept", "*/*").timeout(std::time::Duration::from_secs(15)).call() {
        Ok(r) => {
            let mut b = Vec::new();
            r.into_reader().take(3_000_000).read_to_end(&mut b).map_err(|e| FetchError::Other(e.to_string()))?;
            Ok(String::from_utf8_lossy(&b).into_owned())
        }
        Err(ureq::Error::Status(c, _)) if c == 429 || c == 403 => Err(FetchError::Refused(c)),
        Err(e) => Err(FetchError::Other(e.to_string())),
    }
}

/// Fetch every news feed that is not backing off. Returns the headlines and which sources failed.
/// What a news round returns: headlines, the sources that failed, and each source's own logo URL where its
/// feed offers one.
pub struct NewsRound {
    pub items: Vec<Item>,
    pub failures: Vec<(String, FetchError)>,
    pub logos: Vec<(String, String)>,
    /// Sources whose feed is down right now (failed this round, or backing off after earlier failures).
    pub down: Vec<String>,
}

pub fn fetch_news(backoff: &mut Backoff, now: u64) -> NewsRound {
    let (mut items, mut failures, mut logos, mut down) = (Vec::new(), Vec::new(), Vec::new(), Vec::<String>::new());
    for (name, url) in NEWS_FEEDS {
        if !backoff.allowed(name, now) {
            down.push(name.to_string());
            continue;
        }
        match get(url) {
            Ok(body) => {
                backoff.ok(name);
                // AP's channel image would be Google's logo, and no AP logo is licensed here: AP shows as text only.
                if let Some(l) = chyron::parse_channel_logo(&body).filter(|_| name != "AP") {
                    logos.push((name.to_string(), l));
                }
                let mut got = chyron::parse_rss(&body, name);
                if name == "AP" {
                    for i in &mut got {
                        i.text = strip_publisher(&i.text).to_string();
                    }
                }
                items.extend(got);
            }
            Err(e) => {
                backoff.failed(name, &e, now);
                down.push(name.to_string());
                failures.push((name.to_string(), e));
            }
        }
    }
    NewsRound { items, failures, logos, down }
}

/// One round of the alert pipeline (W987, R-W6): NWS land alerts, NWS Great Lakes marine alerts and the IPAWS
/// archive, each fetched once. The ticker, the takeover, the map shading, the alert pill and the tour all read it.
pub fn fetch_round(now_unix: i64) -> super::alerts::Round {
    let since = chrono::DateTime::from_timestamp(now_unix - 24 * 3600, 0).map(|d| d.format("%Y-%m-%dT%H:%M:%S.000z").to_string()).unwrap_or_default();
    super::alerts::fetch_round_with(super::live::alerts, || get("https://api.weather.gov/alerts/active?region=GL").ok(), || get(&chyron::ipaws_url(&since)).ok())
}

/// The same round as ticker items.
pub fn fetch_alerts(now_unix: i64) -> Vec<Item> {
    fetch_round(now_unix).items(now_unix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_source_backs_off_30_then_60_then_120_min_and_other_errors_do_not_trigger_a_long_back_off_and_so() {
        // Merged from `a_refused_source_backs_off_30_then_60_then_120_minutes_and_recovers` and `other_errors_do_not_trigger_a_long_back_off_and_sources_are_independent`; each runs in its own closure.
        (|| {
        let mut b = Backoff::default();
        assert!(b.allowed("Buffalo News", 0));
        b.failed("Buffalo News", &FetchError::Refused(429), 0);
        assert!(!b.allowed("Buffalo News", 1799));
        assert!(b.allowed("Buffalo News", 1800), "30 min");
        b.failed("Buffalo News", &FetchError::Refused(429), 1800);
        assert!(!b.allowed("Buffalo News", 1800 + 3599));
        assert!(b.allowed("Buffalo News", 1800 + 3600), "60 min");
        b.failed("Buffalo News", &FetchError::Refused(403), 10_000);
        assert!(b.allowed("Buffalo News", 10_000 + 7200), "120 min");
        b.failed("Buffalo News", &FetchError::Refused(403), 20_000);
        assert!(!b.allowed("Buffalo News", 20_000 + 7199), "capped at 2 h, not growing past it");
        assert!(b.allowed("Buffalo News", 20_000 + 7200));
        b.ok("Buffalo News");
        b.failed("Buffalo News", &FetchError::Refused(429), 30_000);
        assert!(b.allowed("Buffalo News", 30_000 + 1800), "a success resets the count");
    })();
        (|| {
        let mut b = Backoff::default();
        b.failed("WIVB", &FetchError::Other("timeout".into()), 0);
        assert!(b.allowed("WIVB", 1), "a timeout is simply retried next round");
        b.failed("WKBW", &FetchError::Refused(429), 0);
        assert!(b.allowed("WIVB", 1) && !b.allowed("WKBW", 1));
    })();
    }

    #[test]
    fn ap_headlines_lose_the_publisher_suffix_google_adds() {
        assert_eq!(strip_publisher("Spain's far right will play kingmaker - AP News"), "Spain's far right will play kingmaker");
        assert_eq!(strip_publisher("No suffix here"), "No suffix here");
        assert!(NEWS_FEEDS.iter().any(|(n, _)| *n == "AP"));
    }

    #[test]
    fn the_polling_rates_are_gentle() {
        assert!(NEWS_EVERY_SECS >= 600, "news no more often than every 10 minutes");
        assert!(ALERTS_EVERY_SECS >= 60);
        assert!(NEWS_FEEDS.iter().all(|(_, u)| u.starts_with("https://")));
    }

    /// Live (gentle: one fetch each): `cargo test -p mde-video live_chyron -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_chyron_feeds() {
        let mut b = Backoff::default();
        let round = fetch_news(&mut b, 0);
        let (news, failures) = (round.items, round.failures);
        println!("{} headlines; failures: {:?}; logos: {:?}", news.len(), failures, round.logos.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>());
        let alerts = fetch_alerts(chrono::Utc::now().timestamp());
        println!("{} alerts", alerts.len());
        let now = chrono::Utc::now().timestamp();
        for i in chyron::order(alerts.into_iter().chain(news).collect(), now).iter().take(6) {
            println!("  {}", i.line());
        }
        assert!(!news_is_empty(&failures));
    }

    fn news_is_empty(f: &[(String, FetchError)]) -> bool {
        f.len() == NEWS_FEEDS.len()
    }
}
