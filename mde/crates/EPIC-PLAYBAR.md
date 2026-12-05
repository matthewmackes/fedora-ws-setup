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
