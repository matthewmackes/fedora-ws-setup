# Back End Stack maintenance (W1460–W1485)

One watched maintenance run for the Back End Stack server (172.20.0.2): update, stop, reboot, start, reconnect, shown live on every Leanback TV.

## Parts

| Where | What |
|-------|------|
| `mde/server/arr-stack/maint/mde-backend-maint` | The run (Python 3.6, root). `preflight`, `run <plan> [--dry-run] [--security-only]`, `resume`, `cancel`, `rollback [--dry-run]`. |
| `mde-backend-maint@<plan>.service` | Runs one plan. `KillMode=process`, `SuccessExitStatus=1 2 3` (the journal, not the unit, says whether it failed). |
| `mde-backend-maint-resume.service` | Boot oneshot: continues a run that rebooted (only when the journal says `running` at phase `reboot`). |
| `mde-backend-maint-api` (+ `.socket`, `@.service`) | Port 8098, token in `X-Api-Key` (`/etc/mde-backend/maint.token`). `POST /maint/start/<plan>` (409 if running), `POST /maint/cancel`, `GET /maint/preflight`. Fixed verbs; no command text reaches a shell. |
| `mde-backend-maint-schedule` (+ timer) | Optional. Inert unless `/etc/mde-backend/schedule` exists (plan, window, days, min gap). Decisions logged to `/var/lib/mde-backend/schedule.log`. |
| `mde-backend-status` | The read-only report on :8099 now carries `maint`, `boot_id`, `kernel`. |
| TV: `mde-media-core/src/arr.rs` (`Maint`, `parse_maint`, `maint_start`, `maint_cancel`), `mde-leanback-app/src/mediamgmt.rs`, `settings/pages.rs` (`media.maint.*` rows, PIN) | Parse, poll (2 s while running or offline), show rows and notices. TV needs `"maint": {"url", "api_key"}` in `arr.json`. |

## Plans

`containers` (pull images, restart) · `full` (dnf upgrade, images, reboot if needed) · `restart` (no updates) · `reboot` (reboot only).

## Phases (journal `phase`)

`preflight → snapshot → drain → stop → update → reboot → boot → start → verify → done | failed | cancelled`

- **snapshot:** arr configs, Jellyfin DBs and settings, Airsonic data volume and `/STORAGE1B/subsonic` (each under 2 GB), image ids; last 3 kept in `/var/lib/mde-backend/snapshots`.
- **drain:** pauses NZBGet (unless already paused) and waits for post-processing.
- **stop:** NZBGet, Sonarr, Radarr, Prowlarr, AIRSONIC, jellyfin-V8, then `pod-arr.service`.
- **start:** reverse order, each gated on its HTTP health URL with one retry. Pod members come back with `pod-arr.service`; Jellyfin and Airsonic start in their own `systemd-run --scope` (a plain `podman start` inside the unit orphans them).
- **cancel:** honoured before `update`; after that the run finishes.

## Journal `/var/lib/mde-backend/maint.json`

`id, plan, result (running|done|failed|cancelled), phase, step, started, ended, downtime_s, containers{name:{state,t,note}}, preflight, snapshot, digests_before, packages, error, notice, log[last 60], boot_id, dry_run`. `history.jsonl` keeps one line per finished run.

## If a run dies mid-way

1. `cat /var/lib/mde-backend/maint.json` — `phase` and `log` say where.
2. `podman ps -a`; start what is down: pod members `systemctl start pod-arr.service`, others `systemd-run --scope --unit=mde-ctr-<name>-$(date +%s) podman start <name>`.
3. Check each container's parent is a live `conmon`, not PID 1 (`ps -o ppid= -p $(podman inspect -f '{{.State.Pid}}' <name>)`). An orphan: `podman stop` (it errors but kills it), then start in a scope.
4. Configs and databases: the newest `snapshots/` folder (restored by hand). Images: `mde-backend-maint rollback` re-tags the pod services' recorded ids and restarts them; Jellyfin and Airsonic are listed but must be recreated by hand from the old id in `digests_before`.
5. Clear a stuck journal by hand only if no run is really active: set `"result": "failed"`.

## Tested

Dry-run on the build host and the server; two real `restart` runs on 2026-12-08. Not yet exercised for real: `containers` and `full` plans, dnf upgrade, reboot + resume, cancel, rollback.
