#!/usr/bin/env python3
"""Box e2e for the YouTube screen (W1227), run as root ON the box like e2e-box.py (reuses its helpers).

Presses OK in exactly two places, both guarded: on the rail entry "YouTube" (only when Home has it focused) and once on the focused card
(only when the screen is the YouTube screen). It never touches Settings, Power or a library page. Red (Watch later) is pressed twice so the
local list ends as it began. Plays whatever card is focused first (the feed, so it can be a live stream) and leaves with Back.

    sudo python3 e2e-youtube.py [--user leanback]
"""
import importlib.util, os, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("e2e", os.path.join(HERE, "e2e-box.py"))
e = importlib.util.module_from_spec(spec)
spec.loader.exec_module(e)
check, state, wait_state = e.check, e.state, e.wait_state


def main():
    pid = e.pid_of("mde-leanback")
    if not check("mde-leanback is running", pid):
        return 1
    crashes_before = e.crashes()
    with e.fake.Remote() as r:
        end = time.time() + 14
        while time.time() < end and not e.has_device_open(pid, e.fake.NAME):
            time.sleep(0.5)
        if not check("the virtual remote was picked up", e.has_device_open(pid, e.fake.NAME)):
            return 1
        for _ in range(5):  # get to Home: Back is harmless everywhere
            if state().get("screen") == "home":
                break
            r.press("back")
            time.sleep(1.2)
        r.press("left")
        time.sleep(0.5)
        if not check("Home is showing", state().get("screen") == "home", state()):
            return 1
        check("the rail has a YouTube entry", "YouTube" in (state().get("rail") or []), state())
        if not check("Down reaches YouTube", e.goto(r, "YouTube"), state()):
            return 1
        if state().get("focused_label") != "YouTube" or state().get("screen") != "home":
            print("ABORT: focus is not on YouTube, refusing to press OK", state())
            return 1
        r.press("ok")
        s = wait_state(lambda s: s.get("screen") == "youtube", timeout=10)
        if not check("OK opens the YouTube screen", s.get("screen") == "youtube", s):
            return 1
        time.sleep(2)
        check("the app stays up on the YouTube screen", e.pid_of("mde-leanback") == pid and state().get("screen") == "youtube", state())
        # One colour key, pressed twice so Watch later ends as it began.
        r.press("red")
        time.sleep(0.8)
        r.press("red")
        time.sleep(0.8)
        check("Red twice (Watch later on, then off) leaves the screen up", e.pid_of("mde-leanback") == pid and state().get("screen") == "youtube", state())
        if state().get("screen") != "youtube":
            print("ABORT: not on the YouTube screen, refusing to press OK", state())
            return 1
        r.press("ok")
        # Either the player opens (a lead-in or the video), or the app says why it cannot (a live event that has not begun) and stays on the guide.
        s = wait_state(lambda s: s.get("screen") not in ("youtube", None) or "Going back to the guide" in (s.get("status") or ""), timeout=60)
        player = s.get("screen") not in ("youtube", None)
        graceful = "Going back to the guide" in (s.get("status") or "")
        check("OK on a card opens the player, or says why not and stays on the guide", player or graceful, s)
        print("NOTE  result:", "player " + str(s.get("screen")) if player else "stayed on the guide: " + str(s.get("status"))[:90])
        time.sleep(6)
        check("the app is still up after the card", e.pid_of("mde-leanback") == pid, state())
        # Leave with Back, one press per screen, never a press at Home (Back at Home opens the Leave prompt).
        for _ in range(3):
            scr = state().get("screen")
            if scr in ("home", None):
                break
            if scr == "leave":
                r.press("back")  # cancels the prompt
                time.sleep(1.2)
                continue
            r.press("back")
            time.sleep(1.5)
        s = wait_state(lambda s: s.get("screen") == "home", timeout=10)
        check("Back leaves the player/guide and ends on Home", s.get("screen") == "home", s)
    check("no new crash lines", e.crashes() == crashes_before)
    failed = [n for n, ok in e.results if not ok]
    print(f"\n{len(e.results) - len(failed)}/{len(e.results)} passed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
