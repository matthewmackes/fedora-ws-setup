#!/usr/bin/env python3
"""Transition smoke for Video↔GUI on the Settop box (run as root on .21)."""
import importlib.util, json, os, pwd, signal, subprocess, sys, time

USER = "leanback"
UID = pwd.getpwnam(USER).pw_uid
RUN = f"/run/user/{UID}"
STATE = f"{RUN}/mde-leanback-state.json"
spec = importlib.util.spec_from_file_location("fake_remote", "/root/fake-remote.py")
fake = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fake)
results = []


def check(name, ok, detail=""):
    results.append((name, bool(ok)))
    print(("PASS  " if ok else "FAIL  ") + name + (f"   [{detail}]" if detail else ""), flush=True)
    return bool(ok)


def sh(args, user=None, timeout=30):
    env = os.environ.copy()
    if user:
        pw = pwd.getpwnam(user)
        env["HOME"] = pw.pw_dir
        env["XDG_RUNTIME_DIR"] = f"/run/user/{pw.pw_uid}"
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path=/run/user/{pw.pw_uid}/bus"
        return subprocess.run(["sudo", "-u", user, "-E", "--"] + args, capture_output=True, text=True, timeout=timeout, env=env)
    return subprocess.run(args, capture_output=True, text=True, timeout=timeout)


def state():
    try:
        return json.load(open(STATE))
    except Exception:
        return {}


def wait_state(pred, timeout=8.0):
    end = time.time() + timeout
    while time.time() < end:
        s = state()
        if s and pred(s):
            return s
        time.sleep(0.2)
    return state()


def pid_of(name):
    r = subprocess.run(["pgrep", "-u", str(UID), "-x", name[:15]], capture_output=True, text=True)
    return [int(x) for x in r.stdout.split() if x]


def has_device_open(pid, devname):
    for n in os.listdir("/sys/class/input"):
        if not n.startswith("event"):
            continue
        try:
            if open(f"/sys/class/input/{n}/device/name").read().strip() == devname:
                return any(os.path.realpath(f"/proc/{pid}/fd/{fd}") == f"/dev/input/{n}" for fd in os.listdir(f"/proc/{pid}/fd"))
        except Exception:
            pass
    return False


def video_status():
    r = sh(["curl", "-sS", "--max-time", "1", "http://127.0.0.1:3848/status"], user=USER)
    if r.returncode != 0 or not r.stdout.strip():
        return {}
    try:
        return json.loads(r.stdout)
    except Exception:
        return {}


def music_status():
    r = sh(["curl", "-sS", "--max-time", "1", "http://127.0.0.1:3847/status"], user=USER)
    if r.returncode != 0 or not r.stdout.strip():
        return {}
    try:
        return json.loads(r.stdout)
    except Exception:
        return {}


def kill_named(prefix15):
    for p in pid_of(prefix15):
        try:
            os.kill(p, signal.SIGTERM)
        except ProcessLookupError:
            pass
    time.sleep(1.0)
    for p in pid_of(prefix15):
        try:
            os.kill(p, signal.SIGKILL)
        except ProcessLookupError:
            pass


def wait_playing(timeout=25.0):
    end = time.time() + timeout
    last = {}
    while time.time() < end:
        last = video_status()
        if last.get("playing"):
            return last
        time.sleep(0.4)
    return last


def main():
    tv = pid_of("mde-leanback")
    if not check("mde-leanback is running", bool(tv)):
        return 1
    tvpid = tv[0]

    kill_named("neighbourhood-vi")
    kill_named("neighbourhood-mu")

    with fake.Remote() as r:
        end = time.time() + 14
        while time.time() < end and not has_device_open(tvpid, fake.NAME):
            time.sleep(0.5)
        if not check("mde-leanback opened the virtual remote", has_device_open(tvpid, fake.NAME)):
            return 1

        # Wake + top of rail.
        r.press("left")
        time.sleep(0.4)
        for _ in range(8):
            r.press("up")
            time.sleep(0.15)
        s = wait_state(lambda s: s.get("screen") == "home" and s.get("focus") == 0)
        first_boot = (s.get("rail") or [None])[0] == "Set up this TV"
        if first_boot:
            r.press("down")
            wait_state(lambda s: s.get("focused_label") == "Video")
        if not check("focused Video", state().get("focused_label") == "Video", state()):
            return 1

        r.press("ok")
        end = time.time() + 12
        while time.time() < end and not pid_of("neighbourhood-vi"):
            time.sleep(0.3)
        vids = pid_of("neighbourhood-vi")
        if not check("Video launched", len(vids) == 1, str(vids)):
            return 1
        time.sleep(2.0)

        # First YouTube title.
        rr = sh(["neighbourhood-video", "--leanback", "--open-youtube", "jNQXAC9IVRw"], user=USER, timeout=25)
        check("open-youtube #1 accepted", rr.returncode == 0, (rr.stderr or rr.stdout)[-160:])
        st = wait_playing(30)
        check("first title reaches Playing", st.get("playing") is True, json.dumps(st)[:200])

        # Back out of player → GUI (fade_gain must restore; pipeline Null).
        r.press("back")
        time.sleep(1.5)
        st = video_status()
        check("Back leaves playback (not playing)", st.get("playing") is False, json.dumps(st)[:200])
        check("one Video process after Back", len(pid_of("neighbourhood-vi")) == 1, str(pid_of("neighbourhood-vi")))

        # Second title: title→title / leave mid-cover must not stick silent.
        rr = sh(["neighbourhood-video", "--leanback", "--open-youtube", "M7lc1UVf-VE"], user=USER, timeout=25)
        check("open-youtube #2 accepted", rr.returncode == 0, (rr.stderr or rr.stdout)[-120:])
        st2 = wait_playing(35)
        check("second title reaches Playing (fade not stuck)", st2.get("playing") is True, json.dumps(st2)[:200])

        # Early Back again.
        r.press("back")
        time.sleep(1.0)
        st3 = video_status()
        check("second Back leaves playback", st3.get("playing") is False, json.dumps(st3)[:200])

        # Music ↔ Video audio exclusivity.
        r.press("home")
        time.sleep(1.2)
        # Host Home: top then Music.
        for _ in range(8):
            r.press("up")
            time.sleep(0.12)
        if (state().get("rail") or [None])[0] == "Set up this TV":
            r.press("down")
            time.sleep(0.3)
        r.press("down")  # Video -> Music
        wait_state(lambda s: s.get("focused_label") == "Music")
        if state().get("focused_label") != "Music":
            check("focused Music before launch", False, state())
        else:
            check("focused Music before launch", True)
            r.press("ok")
            end = time.time() + 12
            while time.time() < end and not pid_of("neighbourhood-mu"):
                time.sleep(0.3)
            check("Music launched", bool(pid_of("neighbourhood-mu")), str(pid_of("neighbourhood-mu")))
            sh(["curl", "-sS", "-X", "POST", "--max-time", "1", "http://127.0.0.1:3847/play"], user=USER)
            time.sleep(1.0)

            # Back to host Home Video and start playback.
            r.press("home")
            time.sleep(1.0)
            for _ in range(8):
                r.press("up")
                time.sleep(0.12)
            if (state().get("rail") or [None])[0] == "Set up this TV":
                r.press("down")
                time.sleep(0.25)
            wait_state(lambda s: s.get("focused_label") == "Video")
            if state().get("focused_label") == "Video":
                r.press("ok")
                time.sleep(1.5)
            sh(["neighbourhood-video", "--leanback", "--open-youtube", "jNQXAC9IVRw"], user=USER, timeout=25)
            ok_dual = False
            detail = ""
            end = time.time() + 30
            while time.time() < end:
                vs = video_status()
                ms = music_status()
                detail = f"v={json.dumps(vs)[:90]} m={json.dumps(ms)[:90]}"
                if vs.get("playing") and (ms.get("playing") is False or not ms):
                    ok_dual = True
                    break
                if vs.get("playing") and ms.get("playing") is True:
                    # keep waiting for pause_sibling
                    pass
                time.sleep(0.5)
            check("Video playing pauses Music (no dual A/V feed)", ok_dual, detail)

        r.press("back")
        time.sleep(0.6)
        r.press("back")

    failed = [n for n, ok in results if not ok]
    print(f"\n{len(results) - len(failed)}/{len(results)} passed" + (f"; FAILED: {failed}" if failed else ""), flush=True)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
