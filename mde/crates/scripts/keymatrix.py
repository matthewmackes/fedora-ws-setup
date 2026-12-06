#!/usr/bin/env python3
"""Every remote button on every kind of screen, with and without something playing (run as root ON the box, nobody touches anything).

For each screen it puts the TV in that state, presses each button once through the virtual remote and records what the app did (screen,
focus, play state, title, status line). It never presses OK unless the focus is somewhere harmless, never presses Back on Home (that opens
the Sleep / Restart / Power off prompt), never sends the sleep key, and stops at once if the app restarts or the TV goes into safe mode.
The result is a table: what each button did, and "no visible effect" where nothing changed (for a person to judge: many buttons
legitimately do nothing on a screen).

    sudo ./keymatrix.py [--user leanback] [--only home-idle,playback,...] [--out /tmp/keymatrix.md]
"""
import importlib.util, json, os, pwd, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("fake_remote", os.path.join(HERE, "fake-remote.py"))
fake = importlib.util.module_from_spec(spec); spec.loader.exec_module(fake)

ARGS = sys.argv[1:]
def arg(name, default):
    return ARGS[ARGS.index(name) + 1] if name in ARGS else default
USER = arg("--user", "leanback")
ONLY = [s for s in arg("--only", "").split(",") if s]
OUT = arg("--out", "/tmp/keymatrix.md")
UID = pwd.getpwnam(USER).pw_uid
STATE = f"/run/user/{UID}/mde-leanback-state.json"
HOME_DIR = pwd.getpwnam(USER).pw_dir
SAFE_FLAG = f"{HOME_DIR}/.local/state/mde/tv-safe-mode"
SAFE_OK = {"Movies", "TV", "Live TV", "YouTube", "Music", "Radio", "Podcasts", "WNY Now"}

# Every button the app understands, except the sleep key (it fades the TV out). Volume and mute are put back straight after.
ALL_KEYS = ["up", "down", "left", "right", "ok", "back", "home", "menu", "info", "guide", "chup", "chdown", "volup", "voldown", "mute",
            "playpause", "play", "pause", "stop", "rewind", "fastforward", "next", "previous", "red", "green", "yellow", "blue",
            "search", "subtitles", "audio", "pageup", "pagedown", "0", "5", "9"]
# On a media page OK, Play and the colour keys start playback or recording, which reports plays and resume points to the household's
# real servers (Airsonic scrobbles, Jellyfin progress) and cannot be undone. So pages only get the keys that look and move.
PAGE_KEYS = ["up", "down", "left", "right", "info", "menu", "pageup", "pagedown", "5"]
# Likewise the colour keys while a channel plays: Red records it, Blue plays your own copy from the server.
PLAYING_KEYS = [k for k in ALL_KEYS if k not in ("red", "green", "yellow", "blue")]


def state():
    try:
        with open(STATE) as f:
            return json.load(f)
    except Exception:
        return {}


def wait_for(pred, timeout=8.0):
    end = time.time() + timeout
    while time.time() < end:
        s = state()
        if s and pred(s):
            return s
        time.sleep(0.2)
    return state()


def pid():
    r = subprocess.run(["pgrep", "-u", str(UID), "-x", "mde-leanback"], capture_output=True, text=True)
    return r.stdout.split()[0] if r.stdout.split() else None


def sig(s=None):
    s = s or state()
    np = s.get("now_playing") or {}
    return {"screen": s.get("screen"), "depth": s.get("depth"), "focus": s.get("focused_label") or s.get("focus"),
            "playing": np.get("playing") if np else None, "title": np.get("title") if np else None, "status": s.get("status") or ""}


def describe(a, b):
    """What changed from a to b, in words."""
    bits = []
    if a["screen"] != b["screen"]:
        bits.append(f"screen {a['screen']} → {b['screen']}")
    if a["focus"] != b["focus"] and b["screen"] == a["screen"]:
        bits.append(f"focus {a['focus']} → {b['focus']}")
    if a["playing"] != b["playing"]:
        bits.append("playback " + {True: "started/resumed", False: "paused", None: "stopped"}.get(b["playing"], str(b["playing"])))
    if a["title"] != b["title"]:
        bits.append(f"title {a['title']} → {b['title']}")
    if b["status"] and b["status"] != a["status"]:
        bits.append(f"says “{b['status']}”")
    return "; ".join(bits)


class Abort(Exception):
    pass


def guard(pid0):
    if os.path.exists(SAFE_FLAG):
        raise Abort("the TV went into safe mode")
    if pid() != pid0:
        raise Abort("the app restarted (it crashed or was killed)")


def main():
    pid0 = pid()
    if not pid0:
        print("mde-leanback is not running"); return 1
    results = []   # (state name, key, text)
    with fake.Remote() as r:
        time.sleep(12)  # the reader rescans every 3 s; be patient
        wait_for(lambda s: "focus" in s, 10)

        def press(key, gap=0.35):
            r.press(key, gap=gap)

        def to_top():
            for _ in range(14):
                press("up", gap=0.22)
            time.sleep(1.2)

        def home():
            if state().get("screen") == "leave":
                press("back"); time.sleep(1.0)
            if state().get("screen") != "home":
                press("home"); wait_for(lambda s: s.get("screen") == "home", 6)
            time.sleep(0.6)

        def goto(label):
            to_top()
            for _ in range(14):
                if state().get("focused_label") == label:
                    time.sleep(0.8)
                    if state().get("focused_label") == label:
                        return True
                press("down", gap=0.4); time.sleep(0.2)
            return state().get("focused_label") == label

        def enter(label, screen_not=("home",)):
            home()
            if not goto(label) or label not in SAFE_OK and label != "Settings":
                return False
            press("ok")
            s = wait_for(lambda s: s.get("screen") not in screen_not, 10)
            time.sleep(2.0)
            return s.get("screen") not in screen_not

        def stop_playback():
            if (state().get("now_playing") or {}).get("title") is not None:
                home(); press("stop"); time.sleep(1.5)

        def start_stream():
            home()
            if not goto("Live TV"):
                print("  [setup] could not focus Live TV:", sig(), flush=True)
                return False
            press("ok")
            if wait_for(lambda s: s.get("screen") == "live", 12).get("screen") != "live":
                print("  [setup] the Live guide did not open:", sig(), flush=True)
                return False
            time.sleep(5)
            press("ok")
            s = wait_for(lambda s: s.get("screen") == "playback", 8)
            if s.get("screen") != "playback":
                print("  [setup] OK in the guide did not start the picture; trying the second choice:", sig(), flush=True)
                press("down", gap=0.5); press("ok")
                s = wait_for(lambda s: s.get("screen") == "playback", 20)
            time.sleep(6)
            if s.get("screen") != "playback":
                print("  [setup] never reached the player:", sig(), flush=True)
            return s.get("screen") == "playback"

        # ---- the states: how to get into each, what screen it is, and which keys to try ----
        def st_home_idle():
            stop_playback(); home(); return goto("Movies")
        def st_home_playing():
            stop_playback()
            if not start_stream(): return False
            press("home"); wait_for(lambda s: s.get("screen") == "home", 6); time.sleep(2); return goto("Movies")
        def st_playback():
            stop_playback(); return start_stream()
        def st_guide_playing():
            stop_playback()
            if not start_stream(): return False
            press("back"); return wait_for(lambda s: s.get("screen") == "live", 6).get("screen") == "live"
        def page(label, with_media=False):
            def f():
                stop_playback()
                if with_media and not start_stream(): return False
                if with_media:
                    press("home"); wait_for(lambda s: s.get("screen") == "home", 6); time.sleep(1.5)
                return enter(label)
            return f

        STATES = [
            ("home-idle", "home", ALL_KEYS, st_home_idle),
            ("home-playing", "home", PLAYING_KEYS, st_home_playing),
            ("playback", "playback", PLAYING_KEYS, st_playback),
            ("live-guide-playing", "live", [k for k in PLAYING_KEYS if k != "ok"], st_guide_playing),
            ("tv-page", None, PAGE_KEYS, page("TV")),
            ("tv-page-playing", None, PAGE_KEYS, page("TV", True)),
            ("movies-page", None, PAGE_KEYS, page("Movies")),
            ("music-page", None, PAGE_KEYS, page("Music")),
            ("youtube-page", None, PAGE_KEYS, page("YouTube")),
            ("settings", "settings", ["up", "down", "left", "right", "info", "menu", "pageup", "pagedown", "5"], page("Settings")),
        ]

        for name, expect, keys, setup in STATES:
            if ONLY and name not in ONLY:
                continue
            print(f"== {name}", flush=True)
            try:
                ok = setup()
                guard(pid0)
                if not ok:
                    results.append((name, "(setup)", "could not reach this state; skipped")); print("  setup failed", flush=True); continue
                want = expect or state().get("screen")
                for key in keys:
                    guard(pid0)
                    s0 = state()
                    # Never act blind: OK only on a harmless focus, Back never on Home, nothing at all on the leave prompt.
                    if s0.get("screen") == "leave":
                        press("back"); time.sleep(1.0); s0 = state()
                    if key == "ok" and s0.get("screen") == "home" and s0.get("focused_label") not in SAFE_OK:
                        results.append((name, key, "skipped: focus is not on a harmless entry")); continue
                    if key == "back" and s0.get("screen") == "home":
                        results.append((name, key, "skipped on Home (it opens the power prompt; covered by e2e-box.py)")); continue
                    a = sig(s0)
                    press(key); time.sleep(1.6)
                    b = sig()
                    if key == "volup":
                        press("voldown"); time.sleep(0.5)
                    elif key == "voldown":
                        press("volup"); time.sleep(0.5)
                    elif key == "mute":
                        press("mute"); time.sleep(0.5)
                    text = describe(a, b) or "no visible effect"
                    results.append((name, key, text)); print(f"  {key:12s} {text}", flush=True)
                    guard(pid0)
                    # Back to the state if the key moved us (or stopped what was playing).
                    now = state()
                    expected_playing = name in ("home-playing", "playback", "live-guide-playing", "tv-page-playing")
                    playing_now = (now.get("now_playing") or {}).get("title") is not None
                    drifted = now.get("screen") != want or (expected_playing and not playing_now)
                    if drifted:
                        ok = setup(); guard(pid0)
                        if not ok:
                            results.append((name, "(restore)", "could not get back into this state; the rest of it was skipped")); break
            except Abort as e:
                results.append((name, "(abort)", str(e))); print("ABORT:", e, flush=True); break
        # leave the TV tidy: nothing playing, on Home
        try:
            stop_playback(); home()
        except Exception:
            pass

    lines = ["| Screen | Button | What happened |", "|---|---|---|"]
    for name, key, text in results:
        lines.append(f"| {name} | {key} | {text} |")
    with open(OUT, "w") as f:
        f.write("\n".join(lines) + "\n")
    quiet = [(n, k) for n, k, t in results if t == "no visible effect"]
    print(f"\n{len(results)} results; {len(quiet)} with no visible effect; table in {OUT}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
