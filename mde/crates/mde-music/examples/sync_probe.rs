//! Try the write-back calls against the real server and put everything back as it was.
//!
//!     cargo run -p mde-music --example sync_probe
//!
//! Uses the first Subsonic/Airsonic server in the saved places. It stars then un-stars one song, rates it then clears the rating, saves
//! then deletes a bookmark, sends a "now playing" (not a play count), and saves then (only when none is saved) saves and clears a play queue.
use nm::backend::subsonic::SubsonicBackend;
use nm::backend::MediaBackend;
use nm::model::BackendKind;

fn main() -> anyhow::Result<()> {
    let show_bookmarks = std::env::args().any(|a| a == "--show-bookmarks");
    let clear_only = std::env::args().any(|a| a == "--clear-queue");
    let servers = nm::places::list_servers()?;
    let target = servers.into_iter().find(|s| s.kind == BackendKind::Subsonic).ok_or_else(|| anyhow::anyhow!("no Subsonic/Airsonic server in the saved places"))?;
    println!("server: {} ({})", target.name, target.base_url);
    let be = SubsonicBackend::connect(&target)?;
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--rating") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        println!("rating of {id}: {:?}", be.song_rating(&id)?);
        return Ok(());
    }
    if let Some(i) = args.iter().position(|a| a == "--clear-rating") {
        let id = args.get(i + 1).cloned().unwrap_or_default();
        be.set_rating(&id, 0)?;
        println!("rating of {id} cleared: {:?}", be.song_rating(&id)?);
        return Ok(());
    }
    if std::env::args().any(|a| a == "--queue") {
        match be.play_queue_tracks()? {
            Some((tracks, current, pos, by)) => println!("saved queue: {} songs, current {:?} ({}), at {} s, saved by {by:?}", tracks.len(), current, tracks.iter().find(|t| Some(&t.id) == current.as_ref()).map(|t| t.title.as_str()).unwrap_or("?"), pos / 1000),
            None => println!("no saved queue"),
        }
        return Ok(());
    }
    if std::env::args().any(|a| a == "--retention-dry") {
        // Read-only: what the podcast sweep would delete. Played flags come from this machine's own library file (empty here).
        let eps = be.podcast_episode_states()?;
        let mut by_status = std::collections::BTreeMap::new();
        for e in &eps {
            *by_status.entry(e.status.clone()).or_insert(0) += 1;
        }
        println!("server holds {} episodes: {by_status:?}", eps.len());
        let played: std::collections::BTreeSet<String> = eps.iter().map(|e| format!("pc:{}", e.id)).collect();
        let starred: std::collections::BTreeSet<String> = be.starred_song_ids()?.into_iter().collect();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
        println!("if every episode were played, the sweep would remove: {:?} (cap {})", nm::retention::deletable(&eps, &played, &starred, now, 7), nm::retention::MAX_PER_SWEEP);
        return Ok(());
    }
    if std::env::args().any(|a| a == "--starred") {
        println!("starred songs: {:?}", be.starred_song_ids()?);
        return Ok(());
    }
    if std::env::args().any(|a| a == "--albums") {
        let t = std::time::Instant::now();
        match be.albums() {
            Ok(a) => println!("albums: {} in {:?}; first: {:?}", a.len(), t.elapsed(), a.first().map(|x| (&x.name, &x.artist, &x.id))),
            Err(e) => println!("albums failed: {e:#}"),
        }
        let t = std::time::Instant::now();
        match be.artists() {
            Ok(a) => println!("artists: {} in {:?}", a.len(), t.elapsed()),
            Err(e) => println!("artists failed: {e:#}"),
        }
        return Ok(());
    }
    if show_bookmarks {
        for b in be.bookmarks()? {
            println!("bookmark {} {:?} at {} ms: {:?}", b.entry_id, b.title, b.position_ms, b.comment);
        }
        return Ok(());
    }
    if clear_only {
        be.save_play_queue(&[], None, 0)?;
        println!("play queue now: {:?}", be.play_queue()?);
        return Ok(());
    }
    let mut song = None;
    for q in ["", "the", "love", "e", "a"] {
        if let Some(t) = be.search(q)?.tracks.into_iter().next() {
            song = Some(t);
            break;
        }
    }
    let song = song.ok_or_else(|| anyhow::anyhow!("the server has no songs"))?;
    println!("using song {} \u{2014} {}", song.id, song.title);

    be.set_favorite(&song.id, true)?;
    be.set_favorite(&song.id, false)?;
    println!("star / unstar: ok");

    be.set_rating(&song.id, 4)?;
    be.set_rating(&song.id, 0)?;
    println!("rating set / cleared: ok");

    be.create_bookmark(&song.id, 12_345, "sync probe")?;
    let found = be.bookmarks()?.into_iter().find(|b| b.entry_id == song.id && b.comment == "sync probe");
    println!("bookmark saved and read back: {:?}", found.as_ref().map(|b| b.position_ms));
    anyhow::ensure!(found.map(|b| b.position_ms) == Some(12_345), "the bookmark did not come back");
    be.delete_bookmark(&song.id)?;
    anyhow::ensure!(!be.bookmarks()?.iter().any(|b| b.entry_id == song.id && b.comment == "sync probe"), "the bookmark was not deleted");
    println!("bookmark deleted: ok");

    be.scrobble_at(&song.id, chrono::Utc::now().timestamp_millis(), false)?;
    println!("now playing: ok");

    // The saved play queue is the household's: only try it when nothing is saved, and clear it again afterwards. (An earlier version of
    // this probe overwrote a saved queue it could not restore; never touch one that is there.)
    match be.play_queue()? {
        Some(q) => println!("a play queue is saved ({} items, current {:?}); not touching it", q.ids.len(), q.current),
        None => {
            be.save_play_queue(&[song.id.clone()], Some(&song.id), 4_000)?;
            let back = be.play_queue()?;
            println!("queue saved and read back: {back:?}");
            anyhow::ensure!(back.as_ref().map(|q| q.ids.clone()) == Some(vec![song.id.clone()]), "the queue did not come back");
            be.save_play_queue(&[], None, 0)?;
            println!("queue cleared again: {:?}", be.play_queue()?);
        }
    }
    println!("ALL OK");
    Ok(())
}
