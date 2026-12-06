#!/usr/bin/env python3
"""End-to-end test of the MDE TV appliance, run as root ON the box (no one touches anything).

A virtual remote presses real keys; the appliance's own input reader picks them up; after every step we assert on the
state file `mde-leanback` writes (which screen, what is focused). It also opens Movies from the rail, takes a screenshot of
the window, and checks that nothing crashed. Exit code 0 = everything passed.

    sudo ./e2e-box.py [--user leanback]
"""
import glob
import importlib.util, json, os, pwd, signal, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("fake_remote", os.path.join(HERE, "fake-remote.py"))
fake = importlib.util.module_from_spec(spec); spec.loader.exec_module(fake)

USER = sys.argv[sys.argv.index("--user") + 1] if "--user" in sys.argv else "leanback"
UID = pwd.getpwnam(USER).pw_uid
RUN = f"/run/user/{UID}"
STATE = f"{RUN}/mde-leanback-state.json"
SHOT = f"{RUN}/mde-leanback-screenshot.png"
CRASH = f"{pwd.getpwnam(USER).pw_dir}/.local/state/mde/crashes.log"
results = []


def check(name, ok, detail=""):
    results.append((name, bool(ok)))
    print(("PASS  " if ok else "FAIL  ") + name + (f"   [{detail}]" if detail and not ok else ""), flush=True)
    return bool(ok)


def state():
    try:
        with open(STATE) as f:
            return json.load(f)
    except Exception:
        return {}


def wait_state(pred, timeout=6.0):
    end = time.time() + timeout
    while time.time() < end:
        s = state()
        if s and pred(s):
            return s
        time.sleep(0.15)
    return state()


def pid_of(name):
    r = subprocess.run(["pgrep", "-u", str(UID), "-x", name[:15]], capture_output=True, text=True)
    return int(r.stdout.split()[0]) if r.stdout.split() else None


def crashes():
    try:
        return len([l for l in open(CRASH).read().split() if l.strip()])
    except FileNotFoundError:
        return 0


def has_device_open(pid, devname):
    # find the event node of our virtual device and see whether mde-leanback holds it open
    for n in os.listdir("/sys/class/input"):
        if not n.startswith("event"):
            continue
        try:
            if open(f"/sys/class/input/{n}/device/name").read().strip() == devname:
                return any(os.path.realpath(f"/proc/{pid}/fd/{fd}") == f"/dev/input/{n}" for fd in os.listdir(f"/proc/{pid}/fd"))
        except Exception:
            pass
    return False


def goto(r, label, max_steps=16):
    """Move the rail focus to `label`: all the way up, then Down until it is focused. Never presses OK."""
    for _ in range(max_steps):
        r.press("up", gap=0.15)
    wait_state(lambda s: s.get("focus") == 0)
    for _ in range(max_steps):
        if state().get("focused_label") == label:
            return True
        r.press("down", gap=0.3)
        time.sleep(0.15)
    return state().get("focused_label") == label


def main():
    pid = pid_of("mde-leanback")
    if not check("mde-leanback is running", pid):
        return 1
    crashes_before = crashes()
    s = wait_state(lambda s: s.get("screen") == "home")
    # On a TV that has not been set up yet Home has a leading "Set up this TV" entry (and starts on it).
    first_boot = "Set up this TV" in (s.get("rail") or [])
    rail = s.get("rail") or []
    check("Home has a rail with Movies, Music, Settings and Power", all(x in rail for x in ("Movies", "Music", "Settings", "Power")), s)
    if first_boot:
        print("NOTE  first-boot Home: stepping past the setup entry before the usual checks")

    with fake.Remote() as r:
        # the reader rescans every 3 s
        end = time.time() + 14
        while time.time() < end and not has_device_open(pid, fake.NAME):
            time.sleep(0.5)
        if not check("mde-leanback opened the virtual remote (its reader found it)", has_device_open(pid, fake.NAME)):
            return 1

        # Start from a known place whatever earlier runs left behind: a harmless Left wakes the screensaver (the first key after it
        # only wakes the screen), then Up to the first entry.
        r.press("left"); time.sleep(0.5)
        first = rail[0] if rail else None
        for _ in range(12):
            r.press("up", gap=0.2)
        s = wait_state(lambda s: s.get("focus") == 0)
        check(f"Up reaches the first entry ({first})", s.get("focused_label") == first, s)
        r.press("down")
        s = wait_state(lambda s: s.get("focus") == 1, timeout=3)
        if s.get("focus") != 1:  # a key right after a wake-up can be swallowed: once more
            r.press("down")
            s = wait_state(lambda s: s.get("focus") == 1, timeout=3)
        check("Down moves to the second entry", s.get("focus") == 1 and s.get("focused_label") == (rail[1] if len(rail) > 1 else None), s)
        check("Down reaches Settings", goto(r, "Settings"), state())

        # Never press OK blind: on the wrong entry it could open the Power prompt, and a wrong OK there can suspend or
        # reboot the box. Stop the run instead.
        if state().get("focused_label") != "Settings" or state().get("screen") != "home":
            print("ABORT: focus is not on Settings, refusing to press OK", state())
            return 1
        r.press("ok")
        s = wait_state(lambda s: s.get("screen") == "settings")
        check("OK opens Settings", s.get("screen") == "settings", s)
        check("Settings starts on Network & Internet", (s.get("settings") or {}).get("category") == "Network & Internet", s)

        for _ in range(4):
            r.press("down")
        s = wait_state(lambda s: (s.get("settings") or {}).get("category") == "System")
        check("four Downs reach System", (s.get("settings") or {}).get("category") == "System", s)
        r.press("right")
        s = wait_state(lambda s: (s.get("settings") or {}).get("in_rows"))
        check("Right enters the System rows", (s.get("settings") or {}).get("in_rows") is True, s)
        # On a TV that has not been set up yet, 'Finish setup' comes first.
        first_row = (s.get("settings") or {}).get("row") or ""
        check("the first System row is the version" + (" (or Finish setup on a TV not set up yet)" if first_boot else ""), first_row.startswith("MDE") or (first_boot and first_row.startswith("Finish setup")), s)
        r.press("back")
        s = wait_state(lambda s: (s.get("settings") or {}).get("in_rows") is False)
        check("Back returns to the category list, Settings stays open", s.get("screen") == "settings" and (s.get("settings") or {}).get("in_rows") is False, s)
        r.press("back")
        s = wait_state(lambda s: s.get("screen") == "home")
        check("Back closes Settings", s.get("screen") == "home", s)

        r.press("back")
        s = wait_state(lambda s: s.get("screen") == "leave")
        check("Back on Home opens the Sleep / Restart / Power off prompt", s.get("screen") == "leave", s)
        r.press("back")
        s = wait_state(lambda s: s.get("screen") == "home")
        check("Back closes the prompt (nothing was powered off)", s.get("screen") == "home" and pid_of("mde-leanback") == pid, s)

        # Open Movies from the rail (it is part of the app now), look at it, and come back.
        if not goto(r, "Movies") or state().get("screen") != "home":
            print("ABORT: focus is not on Movies, refusing to press OK", state())
            return 1
        r.press("ok")
        s = wait_state(lambda s: s.get("screen") != "home", timeout=6)
        if s.get("screen") == "home" and s.get("focused_label") == "Movies":  # swallowed or still loading: once more
            r.press("ok")
            s = wait_state(lambda s: s.get("screen") != "home", timeout=10)
        check("OK on Movies opens the Movies pages", s.get("screen") not in (None, "home"), s)
        for _ in range(5):
            if state().get("screen") == "home":
                break
            r.press("back")
            time.sleep(0.8)
        check("Back returns Home from Movies", state().get("screen") == "home", state())
        check("mde-leanback is unaffected", pid_of("mde-leanback") == pid and state().get("screen") == "home", state())

    # A picture of the window (what the appliance draws).
    try:
        os.remove(SHOT)
    except FileNotFoundError:
        pass
    os.kill(pid, signal.SIGUSR1)
    end = time.time() + 6
    while time.time() < end and not (os.path.exists(SHOT) and os.path.getsize(SHOT) > 5000):
        time.sleep(0.3)
    shot_ok = os.path.exists(SHOT) and os.path.getsize(SHOT) > 5000
    connected = any(open(f).read().strip() == "connected" for f in glob.glob("/sys/class/drm/card*-*/status"))
    if not shot_ok and not connected:
        # No display is attached: the compositor has no real output to size the window to, so GTK draws nothing.
        print("SKIP  SIGUSR1 screenshot: no display is connected to the box (nothing can be drawn)")
    else:
        check("SIGUSR1 saves a screenshot of the window", shot_ok)

    check("mde-leanback never crashed during the run", pid_of("mde-leanback") == pid and crashes() == crashes_before, f"crashes {crashes_before}->{crashes()}")
    failed = [n for n, ok in results if not ok]
    print(f"\n{len(results) - len(failed)}/{len(results)} passed" + (f"; FAILED: {failed}" if failed else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
