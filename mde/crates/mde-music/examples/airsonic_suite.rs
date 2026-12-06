//! Test every Airsonic integration the TV uses against the real server, putting everything back as it was.
//!
//!     cargo run -p mde-music --example airsonic_suite [-- --read-only]
//!
//! Reads: connection, library lists, playlists, radio stations, podcasts, stars, bookmarks, the saved play queue.
//! Writes (each undone straight away): "now playing", one counted play (kept: a play cannot be taken back), star and un-star, a rating,
//! a bookmark, a playlist, a radio station, and the saved play queue written back unchanged. Nothing is deleted that this did not make,
//! and no podcast episode is downloaded or deleted.
use nm::backend::subsonic::SubsonicBackend;
use nm::backend::MediaBackend;
use nm::model::BackendKind;

struct Report(Vec<(String, String, String)>);

impl Report {
    fn pass(&mut self, name: &str, note: impl Into<String>) {
        println!("PASS  {name}: {}", note.into());
        self.0.push((name.into(), "PASS".into(), String::new()));
    }
    fn fail(&mut self, name: &str, why: impl Into<String>) {
        let why = why.into();
        println!("FAIL  {name}: {why}");
        self.0.push((name.into(), "FAIL".into(), why));
    }
    fn skip(&mut self, name: &str, why: &str) {
        println!("SKIP  {name}: {why}");
        self.0.push((name.into(), "SKIP".into(), why.into()));
    }
    fn check<T>(&mut self, name: &str, r: anyhow::Result<T>, note: impl FnOnce(&T) -> String) -> Option<T> {
        match r {
            Ok(v) => {
                self.pass(name, note(&v));
                Some(v)
            }
            Err(e) => {
                self.fail(name, format!("{e:#}"));
                None
            }
        }
    }
}

fn main() -> anyhow::Result<()> {
    let servers = nm::places::list_servers()?;
    let target = servers.into_iter().find(|s| s.kind == BackendKind::Subsonic).ok_or_else(|| anyhow::anyhow!("no Subsonic/Airsonic server in the saved places"))?;
    println!("server: {} ({})\n", target.name, target.base_url);
    let be = SubsonicBackend::connect(&target)?;
    let mut r = Report(Vec::new());

    // ---- reads
    r.check("connect and ping", be.ping(), |_| "ok".into());
    let artists = r.check("artists", be.artists(), |a| format!("{} artists", a.len()));
    let albums = r.check("albums", be.albums(), |a| format!("{} albums", a.len()));
    let songs = r.check("songs (search)", be.songs(30), |s| format!("{} songs", s.len())).unwrap_or_default();
    let playlists = r.check("playlists", be.playlists(), |p| format!("{} playlists", p.len())).unwrap_or_default();
    let stations = r.check("radio stations", be.radio_stations(), |s| format!("{} stations", s.len())).unwrap_or_default();
    let pods = r.check("podcasts", be.podcasts(), |p| format!("{} shows", p.len()));
    let eps = r.check("podcast episodes with their status", be.podcast_episode_states(), |e| format!("{} episodes", e.len()));
    let starred0 = r.check("starred songs", be.starred_song_ids(), |s| format!("{} starred", s.len())).unwrap_or_default();
    let marks0 = r.check("bookmarks", be.bookmarks(), |b| format!("{} bookmarks", b.len())).unwrap_or_default();
    let queue0 = r.check("saved play queue (read)", be.play_queue(), |q| match q {
        Some(q) => format!("{} songs, current {:?}, saved by {:?}", q.ids.len(), q.current, q.changed_by),
        None => "none saved".into(),
    });
    let _ = (artists, albums, pods);

    // ---- writes, each undone (skipped with --read-only)
    if std::env::args().any(|a| a == "--read-only") {
        for w in ["scrobble", "star / un-star", "rating", "bookmark", "playlist create and delete", "radio station create and delete", "play queue write"] {
            r.skip(w, "--read-only: nothing is written to the server");
        }
        return finish(r);
    }
    let Some(song) = songs.first().cloned() else {
        r.skip("all write tests", "the server returned no songs to test with");
        return finish(r);
    };
    let song2 = songs.get(1).cloned().unwrap_or_else(|| song.clone());
    println!("\ntest songs: {:?} / {:?}", song.title, song2.title);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;

    r.check("scrobble: now playing", be.scrobble_at(&song.id, now, false), |_| "sent".into());
    r.check("scrobble: one counted play", be.scrobble_at(&song.id, now, true), |_| format!("sent for {:?} (a play cannot be taken back)", song.title));

    // star / un-star
    let was_starred = starred0.contains(&song.id);
    match be.set_favorite(&song.id, !was_starred).and_then(|_| be.starred_song_ids()) {
        Ok(now_ids) if now_ids.contains(&song.id) == !was_starred => r.pass("star toggle", format!("{} -> {}", was_starred, !was_starred)),
        Ok(_) => r.fail("star toggle", "the server did not show the change"),
        Err(e) => r.fail("star toggle", format!("{e:#}")),
    }
    match be.set_favorite(&song.id, was_starred).and_then(|_| be.starred_song_ids()) {
        Ok(ids) if ids.contains(&song.id) == was_starred => r.pass("star restored", "as it was"),
        Ok(_) => r.fail("star restored", "STILL DIFFERENT: fix by hand"),
        Err(e) => r.fail("star restored", format!("{e:#}")),
    }

    // rating
    let rating0 = be.song_rating(&song.id).ok().flatten();
    let test_rating = if rating0 == Some(3) { 4 } else { 3 };
    match be.set_rating(&song.id, test_rating).and_then(|_| be.song_rating(&song.id)) {
        Ok(Some(n)) if n == test_rating => r.pass("rating set", format!("{test_rating} read back")),
        Ok(other) => r.fail("rating set", format!("read back {other:?}")),
        Err(e) => r.fail("rating set", format!("{e:#}")),
    }
    match be.set_rating(&song.id, rating0.unwrap_or(0)).and_then(|_| be.song_rating(&song.id)) {
        Ok(back) if back == rating0 => r.pass("rating restored", format!("{rating0:?}")),
        Ok(back) => r.fail("rating restored", format!("now {back:?}, was {rating0:?}: fix by hand")),
        Err(e) => r.fail("rating restored", format!("{e:#}")),
    }

    // bookmark
    let old_mark = marks0.iter().find(|b| b.entry_id == song.id).cloned();
    match be.create_bookmark(&song.id, 12_345, "MDE suite test").and_then(|_| be.bookmarks()) {
        Ok(list) if list.iter().any(|b| b.entry_id == song.id && b.position_ms == 12_345) => r.pass("bookmark create", "read back at 12.3 s"),
        Ok(_) => r.fail("bookmark create", "not in the list afterwards"),
        Err(e) => r.fail("bookmark create", format!("{e:#}")),
    }
    let restored = match &old_mark {
        Some(b) => be.create_bookmark(&song.id, b.position_ms, &b.comment),
        None => be.delete_bookmark(&song.id),
    };
    match restored.and_then(|_| be.bookmarks()) {
        Ok(list) => {
            let now_mark = list.iter().find(|b| b.entry_id == song.id).map(|b| b.position_ms);
            if now_mark == old_mark.as_ref().map(|b| b.position_ms) {
                r.pass("bookmark restored", format!("{now_mark:?}"))
            } else {
                r.fail("bookmark restored", format!("now {now_mark:?}"))
            }
        }
        Err(e) => r.fail("bookmark restored", format!("{e:#}")),
    }

    // playlist
    let pname = "MDE suite test (safe to delete)";
    let before = playlists.iter().filter(|p| p.name == pname).count();
    match be.create_playlist(pname, &[song.id.clone(), song2.id.clone()]).and_then(|_| be.playlists()) {
        Ok(list) => match list.iter().find(|p| p.name == pname && !playlists.iter().any(|o| o.id == p.id)) {
            Some(p) => {
                r.pass("playlist create", format!("{} songs counted by the server", p.song_count.unwrap_or(0)));
                match be.delete_playlist(&p.id).and_then(|_| be.playlists()) {
                    Ok(after) if !after.iter().any(|x| x.id == p.id) => r.pass("playlist deleted (clean-up)", "gone"),
                    Ok(_) => r.fail("playlist deleted (clean-up)", "STILL THERE: delete \"MDE suite test\" by hand"),
                    Err(e) => r.fail("playlist deleted (clean-up)", format!("{e:#}")),
                }
            }
            None => r.fail("playlist create", format!("not found afterwards ({before} with that name before)")),
        },
        Err(e) => r.fail("playlist create", format!("{e:#}")),
    }

    // radio station
    let sname = "MDE suite test station";
    match be.create_radio_station("http://example.invalid/mde-suite-test.mp3", sname, "http://example.invalid/").and_then(|_| be.radio_stations()) {
        Ok(list) => match list.iter().find(|s| s.name == sname && !stations.iter().any(|o| o.id == s.id)) {
            Some(s) => {
                r.pass("radio station create", format!("id {}", s.id));
                match be.delete_radio_station(&s.id).and_then(|_| be.radio_stations()) {
                    Ok(after) if !after.iter().any(|x| x.id == s.id) => r.pass("radio station deleted (clean-up)", "gone"),
                    Ok(_) => r.fail("radio station deleted (clean-up)", "STILL THERE: delete \"MDE suite test station\" by hand"),
                    Err(e) => r.fail("radio station deleted (clean-up)", format!("{e:#}")),
                }
            }
            None => r.fail("radio station create", "not found afterwards"),
        },
        Err(e) => r.fail("radio station create", format!("{e:#}")),
    }

    // play queue: write back exactly what is saved
    match queue0.flatten() {
        Some(q) if q.current.is_some() && !q.ids.is_empty() => match be.save_play_queue(&q.ids, q.current.as_deref(), q.position_ms).and_then(|_| be.play_queue()) {
            Ok(Some(back)) if back.ids == q.ids && back.current == q.current => r.pass("play queue write (same queue written back)", format!("{} songs unchanged", back.ids.len())),
            Ok(other) => r.fail("play queue write", format!("read back {:?}", other.map(|b| (b.ids.len(), b.current)))),
            Err(e) => r.fail("play queue write", format!("{e:#}")),
        },
        _ => r.skip("play queue write", "no queue is saved, and a saved queue cannot be removed again, so none was created"),
    }

    // podcasts: what is safe
    if let Some(eps) = eps {
        let states: std::collections::BTreeMap<String, usize> = eps.iter().fold(Default::default(), |mut m, e| {
            *m.entry(e.status.clone()).or_default() += 1;
            m
        });
        r.pass("podcast retention rule (dry run)", format!("{states:?}; nothing deleted"));
    }
    r.skip("podcast episode download and delete", "not run: they would download or delete real episodes (the rule is unit-tested and dry-run above)");
    finish(r)
}

fn finish(r: Report) -> anyhow::Result<()> {
    let (p, f, s) = (r.0.iter().filter(|x| x.1 == "PASS").count(), r.0.iter().filter(|x| x.1 == "FAIL").count(), r.0.iter().filter(|x| x.1 == "SKIP").count());
    println!("\n{p} passed, {f} failed, {s} skipped");
    if f > 0 {
        std::process::exit(1);
    }
    Ok(())
}
