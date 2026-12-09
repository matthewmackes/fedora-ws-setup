# Music bed for the nature clips

`Pacific_Drift.mp3` (62 s, 192 kbps) is the track that plays under the between-media nature clips. It was supplied by the project
owner as open source; the file carries no licence or author tags, so **record the track's author and licence here before a
public release**:

- Author: (to be filled in)
- Licence: (to be filled in)

The installer puts it in `/usr/share/mde-tv/music`. Tracks dropped into `/var/lib/mde-media/nature/music` are used as well.
`mde-fetch-nature` picks a random stretch of the track for each clip; `mde-fetch-nature --rescore` re-scores clips already built.
