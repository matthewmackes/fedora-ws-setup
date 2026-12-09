# EPIC: The Playback Bar (P-series), one bottom information bar for all playback

Opened 2026-12-05 from a 15-question interview. Status: designed, not built.

| # | Decision |
|---|---|
| Opens | Info key; any key press; pause (stays open while paused); start of a video / channel change; between videos (YouTube, live channel changes) |
| Shape | Always the bottom third of the screen; overlay on a dark gradient, video stays full size |
| Closes | 5 s after the last interaction; Back closes at once; stays open while paused |
| Left block | Poster/thumbnail (or channel logo); source tag; channel number + name; status chip (New / In Progress / Watched); network quality (signal bars), buffered seconds, clock |
| Main | Title + subtitle; 2-line description; time remaining and "ends at"; posted/aired info |
| Next | Next programme/video/episode with thumbnail; countdown to it at the end; during a commercial: "Your video is loading" |
| Progress | Seek bar in status colour with buffered range; live shows time behind live |
| Controls | Row of Carbon icon buttons (previous, rewind, play/pause, forward, next) |
| Keys | Left/Right seek always; Down moves into the control row; OK activates; Back closes |
| Used by | Live TV (Pluto/Samsung/Tubi), YouTube, Movies/TV/Jellyfin, podcast video, Radio/music full screen (same layout, no picture) |

Implementation notes: one `PlayBar` model in `mde-leanback` (headless, tested) fed by a `PlayInfo` each playback screen supplies; one GTK
view in `mde-leanback-app`; replaces the current per-screen banners. Network quality comes from the player's buffer level and
measured throughput.

## Navigation icons and the mini player (decided 2026-12-05, 10 questions)

| Decision | |
|---|---|
| Icons | Home, Back, Previous, Play/Pause, Next as Carbon icons, amber, like the menu |
| Where | The bottom key-hint row of every screen: always all five, **greyed out when unavailable** (Home/Back where you can leave; transport while something plays; Next/Previous for queues, channels, episodes) |
| Behaviour | Hints only: each shows the remote key that does it; nothing to navigate to |
| Mini player | Whenever audio or video plays and you are not on its player screen; about 1/4 of the screen width, lower right, inside the safe area |
| Picture | Video: live PIP. Audio: album art and the song |
| Controls | Previous, Play/Pause, Next, progress line, and a "return to player" icon |
| Return | Info (and a long press of Play) opens the full player; also a "Now playing" entry in the rail |
| Goes away | When playback ends or is stopped, and while a full-screen player shows |

Built 2026-12-05: the five-icon row (bottom right, greyed when unavailable), the lower-right mini player (live PIP for video, cover and song for audio, Previous / Play-Pause / Next / return icons, a progress line), Info to return to the full player (not on Home, where Info opens the notifications), Back from a player now leaves without stopping it (the Stop key stops), and a commercial break or title lead-in ends if you leave the player. Polish pass 2026-12-06: the bar's control buttons now use the panel look (amber icons, 2 px edge, amber ring on focus). The Home "Now playing" chip (Up from the top of the rail) already does the job of a rail entry, so no separate entry was added. Holding Play/Pause for 0.5 s now also returns to the full player (the press still toggles pause first; keyboard and remote; works whenever something plays and you are off the player, mini player visible or not; verified on the box 2026-12-06). Key-hint icons 2026-12-07: `hints::row` draws a small amber Carbon icon before Back, Home, Info and Stop in a hint line; used on the key tester, the leave prompt and the notifications hints (built and unit-tested for the splitting, **not yet seen on the TV**). Other text hint rows still use `hints::label`. Radio and podcast audio have no page to return to, so Info there only says what is playing.

## The look to use everywhere (owner, 2026-12-05: "I love the look of the nav icons, colors, PIP; continue that look for the full appliance")

Panel: near-black `rgba(8,10,13,0.96)`, 16 px corners, 2 px edge `rgba(255,255,255,0.16)`, 12 px padding. Text: white titles (bold), amber `#ffb347` second line, dim grey for the rest. Icons: Carbon, amber `#ff9a1f`, 30-34 px, dimmed to 28% when unavailable (never removed). Progress: 6 px line, grey track, amber fill. Overlays sit in the lower right inside the safe area; anything that asks a question uses the same panel. New overlays must use these values (see `nav_view.rs`, `choice_view.rs`).

## Home in three columns (owner, 2026-12-08)

Left: the rail, as before. Centre: the big clock in the band the application title used to fill (top of the panel, 330 px at 1080 p), and under it `home_feed.rs`, a feed that drifts upward by itself (26 px/s, rests 5 s at the top and the bottom, then restarts): SYSTEM (notices), NEW ON YOUR SERVER (Jellyfin latest films and shows, refreshed every 10 minutes), NEW SERIES TO ADD (the Hero's list). It shows only; nothing in it takes focus. Right: the column the mini player and the fly-ins (Ring Cache, NZBGet, Prowlarr) keep for themselves; the clock and the feed stop short of it whether or not those are showing. The application title above every page is gone (the small clock sits top centre on every other screen); Home entries no longer carry a one-line description. Back at the very top of Home with something playing opens that player; the power menu is then reached from the Power entry. Seen on the box (app screenshot, see memory "screenshot-the-tv-box"): the clock, the feed and the mini player together; not yet seen with the Ring Cache fly-in showing at the same time.
