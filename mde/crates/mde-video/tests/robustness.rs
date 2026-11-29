//! Round 2 polish: hostile or garbled input never panics, and state machines stay inside their bounds.
use nv::{bufscreen, netinfo, pluto, plutocache, timeshift};

/// A tiny deterministic generator so the "fuzz" cases are the same on every run.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn text(&mut self, alphabet: &[&str], n: usize) -> String {
        (0..n).map(|_| alphabet[(self.next() as usize) % alphabet.len()]).collect()
    }
}

const HLS_BITS: &[&str] = &["#EXTM3U\n", "#EXTINF:5,\n", "#EXTINF:abc,\n", "#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n", "#EXT-X-KEY:\n", "#EXT-X-MEDIA-SEQUENCE:99999999999999999999\n", "#EXT-X-MEDIA:TYPE=AUDIO,URI=\"a\"\n", "#EXT-X-STREAM-INF:BANDWIDTH=x\n", "seg.ts\n", "\"", ",", "=", "#EXT-X-DISCONTINUITY\n", "#EXT-X-TARGETDURATION:-4\n", "\u{0}", "é", "\r\n"];

#[test]
fn hls_parsers_never_panic_on_garbage_and_network_parsers_never_panic_on_garbage() {
    // Merged from `hls_parsers_never_panic_on_garbage` and `network_parsers_never_panic_on_garbage`; each runs in its own closure.
    (|| {
    let mut r = Lcg(7);
    for _ in 0..3000 {
        let n = (r.next() % 30) as usize;
        let t = r.text(HLS_BITS, n);
        let _ = timeshift::parse_master(&t);
        let _ = timeshift::parse_media(&t);
        let _ = timeshift::parse_attrs(&t);
        let _ = timeshift::resolve(&t, &t);
        let _ = timeshift::resolve("https://h/p?q", &t);
    }
})();
    (|| {
    let mut r = Lcg(11);
    let bits: &[&str] = &["Connected to ", "SSID: ", "signal: ", "-70 dBm", "freq: ", "5745.0", "tx retries:\t", "99", "\n", "\t", "rx bitrate: ", "x", "Iface\t", "00000000", "FFFFFFFF", "0003"];
    for _ in 0..3000 {
        let n = (r.next() % 40) as usize;
        let t = r.text(bits, n);
        let _ = netinfo::parse_iw_link(&t);
        let _ = netinfo::parse_station(&t);
        let _ = netinfo::iface_for_ip(&t, std::net::Ipv4Addr::new(10, 0, 0, 1));
        let _ = netinfo::host_port(&t);
    }
})();
}

#[test]
fn host_port_handles_odd_urls_and_pluto_parsers_survive_garbled_json() {
    // Merged from `host_port_handles_odd_urls` and `pluto_parsers_survive_garbled_json`; each runs in its own closure.
    (|| {
    assert_eq!(netinfo::host_port("http://[::1]:8096/x"), Some(("::1".into(), 8096)), "brackets are stripped so the resolver accepts it");
    assert_eq!(netinfo::host_port("https://[2001:db8::1]/x"), Some(("2001:db8::1".into(), 443)));
    assert_eq!(netinfo::host_port("http://host:99999999/x"), None, "an impossible port is not a host");
    assert_eq!(netinfo::host_port("http:///x"), None);
    assert_eq!(netinfo::host_port("ftp://h/x"), Some(("h".into(), 80)));
})();
    (|| {
    let mut r = Lcg(3);
    let bits: &[&str] = &["{", "}", "[", "]", "\"data\"", ":", ",", "\"id\":\"c1\"", "\"name\":\"x\"", "null", "1e999", "\"images\":[{}]", "\"categoryIDs\":5", "\"timelines\":[{\"channelId\":\"c\",\"episodes\":[{}]}]"];
    for _ in 0..3000 {
        let n = (r.next() % 25) as usize;
        let t = r.text(bits, n);
        let _ = pluto::parse_channels(&t);
        let _ = pluto::parse_categories(&t);
        let _ = pluto::parse_timelines(&t);
        let _ = pluto::parse_boot(&t, 0);
    }
})();
}

#[test]
fn the_buffering_screen_stays_in_bounds_under_any_input_sequence_and_health_tolerates_odd_readings() {
    // Merged from `the_buffering_screen_stays_in_bounds_under_any_input_sequence` and `health_tolerates_odd_readings`; each runs in its own closure.
    (|| {
    let mut r = Lcg(5);
    let mut b = bufscreen::BufferScreen::default();
    let mut now = 0u64;
    for _ in 0..20_000 {
        now += r.next() % 120;
        let waiting = r.next() % 3 != 0;
        let step = [bufscreen::Step::ReachingSource, bufscreen::Step::CapturingBuffer, bufscreen::Step::StartingPlayback, bufscreen::Step::Reconnecting][(r.next() % 4) as usize];
        match r.next() % 40 {
            0 => b.cancel(),
            1 => b.retry(now),
            _ => b.update(now, waiting, step),
        }
        let (o, g) = (b.opacity(), b.audio_gain());
        assert!((0.0..=1.0).contains(&o) && (0.0..=1.0).contains(&g), "opacity {o} gain {g}");
        assert!((o + g - 1.0).abs() < 1e-9);
        if let Some(c) = b.countdown_secs(now) {
            assert!(c <= 12, "countdown {c}");
        }
        let _ = b.take_timeout(now);
    }
})();
    (|| {
    let mut h = plutocache::Health::new(0);
    for (i, pos) in [f64::NAN, f64::INFINITY, -5.0, 0.0, 1e12].into_iter().enumerate() {
        h.sample(pos, true, Some(f64::NAN), Some(-1.0), u64::MAX, i as u64 * 1000);
        let _ = (h.level(), h.badge(), h.lines(0));
    }
    h.sample(1.0, true, None, None, 0, 5); // time going backwards
    let (t, _) = plutocache::bar_text("x", &h, Some(f64::NAN), &netinfo::Snapshot::default());
    assert!(!t.is_empty());
})();
}

#[test]
fn the_disk_cache_is_safe_against_two_writers() {
    let dir = std::env::temp_dir().join(format!("nv-robust-{}", std::process::id()));
    let c = plutocache::DiskCache::at(dir.clone());
    let hs: Vec<_> = (0..8)
        .map(|i| {
            let c = c.clone();
            std::thread::spawn(move || {
                for n in 0..40 {
                    let _ = c.store(plutocache::Kind::Guide, &format!("body-{i}-{n}"), 100 + n);
                    let _ = c.load(plutocache::Kind::Guide, 200);
                }
            })
        })
        .collect();
    for h in hs {
        h.join().unwrap();
    }
    let got = c.load(plutocache::Kind::Guide, 200);
    assert!(got.is_some_and(|g| g.body.starts_with("body-")), "whatever won, the file is whole");
    let _ = std::fs::remove_dir_all(dir);
}

mod screens {
    use leanback::{screen::Screen, Action};
    use nv::lb::home::{BrowseScreen, HomeInputs, HomeScreen};

    const ALL: [Action; 30] = [
        Action::Up, Action::Down, Action::Left, Action::Right, Action::Ok, Action::OkLong, Action::Back, Action::Home, Action::Menu,
        Action::Info, Action::Guide, Action::ChannelUp, Action::ChannelDown, Action::PlayPause, Action::Stop, Action::SeekBack,
        Action::SeekForward, Action::Next, Action::Previous, Action::Digit(0), Action::Digit(7), Action::Digit(9), Action::Red, Action::Green,
        Action::Yellow, Action::Blue, Action::Search, Action::PageUp, Action::PageDown, Action::Mute,
    ];

    fn hammer(mut s: Box<dyn Screen>, seed: u64) {
        let mut x = seed;
        let mut now = 0u64;
        for _ in 0..4000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            now += (x >> 40) % 700;
            let a = ALL[((x >> 33) as usize) % ALL.len()];
            let _ = s.handle(a, now);
            let _ = (s.focused(), s.legend());
        }
    }

    #[test]
    fn home_and_browse_survive_any_key_sequence_empty_or_not_and_search_survives_any_key_sequence() {
        // Merged from `home_and_browse_survive_any_key_sequence_empty_or_not` and `search_survives_any_key_sequence`; each runs in its own closure.
        (|| {
        hammer(Box::new(HomeScreen::new(&HomeInputs::default(), true)), 1);
        hammer(Box::new(HomeScreen::new(&HomeInputs::default(), false)), 2);
        hammer(Box::new(BrowseScreen::new(leanback::screen::Route::Home, vec![], 4)), 3);
    })();
        (|| {
        hammer(Box::new(nv::lb::search::SearchScreen::new(Box::new(|_| vec!["news".into()]), true)), 4);
        hammer(Box::new(nv::lb::search::SearchScreen::new(Box::new(|_| vec![]), false)), 5);
    })();
    }

    #[test]
    fn the_navigator_never_loses_its_root_and_always_lets_you_leave() {
        use leanback::screen::{Effect, Navigator};
        let mut nav = Navigator::new(Box::new(HomeScreen::new(&HomeInputs::default(), true)));
        let mut x = 9u64;
        let mut now = 0u64;
        for _ in 0..5000 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            now += (x >> 40) % 900;
            let a = ALL[((x >> 33) as usize) % ALL.len()];
            let _ = nav.dispatch(a, now);
            let _ = nav.tick(now);
            assert!(nav.depth() >= 1, "the root is never popped");
        }
        // From wherever it ended, Back (pressed enough times) leaves Lean Back: no trap (R3).
        let mut left = false;
        for i in 0..40u64 {
            if nav.dispatch(Action::Back, now + 10_000 + i * 100).contains(&Effect::LeaveLeanBack) {
                left = true;
                break;
            }
        }
        assert!(left, "Back must always get out");
    }
}

/// The desktop remote map (`ir::map_key`) and the Lean Back map (`leanback::action::default_evdev`) must agree on
/// what a key code means, or the same remote behaves differently in the two modes.
#[test]
fn the_desktop_and_lean_back_remote_maps_agree() {
    use leanback::Action as A;
    use nv::ir::RemoteKey as K;
    let mut disagreements = vec![];
    for code in 0u16..800 {
        let (Some(k), lb) = (nv::ir::map_key(code), leanback::action::default_evdev(code)) else { continue };
        let ok = match (k, lb) {
            (K::Up, Some(A::Up)) | (K::Down, Some(A::Down)) | (K::Left, Some(A::Left)) | (K::Right, Some(A::Right)) => true,
            (K::Select, Some(A::Ok)) | (K::Back, Some(A::Back)) | (K::Menu, Some(A::Menu | A::Info)) => true,
            (K::Play, Some(A::Play | A::PlayPause)) | (K::Pause, Some(A::Pause | A::PlayPause)) | (K::PlayPause, Some(A::PlayPause)) | (K::Stop, Some(A::Stop)) => true,
            (K::Rewind, Some(A::SeekBack)) | (K::FastForward, Some(A::SeekForward)) | (K::Next, Some(A::Next | A::ChannelUp)) | (K::Previous, Some(A::Previous | A::ChannelDown)) => true,
            _ => false,
        };
        if !ok {
            disagreements.push(format!("code {code}: desktop {k:?}, lean back {lb:?}"));
        }
    }
    assert!(disagreements.is_empty(), "{}", disagreements.join("\n"));
}

/// Machine specific: run with `-- --ignored` on a machine with a remote attached.
#[test]
#[ignore]
fn a_real_remote_receiver_is_found_and_opened() {
    let text = std::fs::read_to_string("/proc/bus/input/devices").unwrap();
    let devs = nv::ir::remote_devices(&text);
    eprintln!("remote devices found: {devs:?}");
    assert!(!devs.is_empty(), "no remote-like device in /proc/bus/input/devices");
    let (tx, _rx) = std::sync::mpsc::channel();
    let n = nv::ir::start_raw(tx);
    assert!(n >= 1, "start_raw opened {n} devices (permissions on /dev/input?)");
}
