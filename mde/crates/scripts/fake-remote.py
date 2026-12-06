#!/usr/bin/env python3
"""A virtual remote control for end-to-end tests of MDE TV (run as root on the box).

Creates a uinput device named "MDE TV test remote" (the word "remote" is what mde-tv's reader looks for, exactly as it
does for a real receiver), waits for the reader's rescan to find it, then presses the keys given on the command line.

    fake-remote.py [--settle 8] down down ok wait:1.5 back

Keys: up down left right ok back home menu info red green yellow blue play pause stop chup chdown volup voldown mute playpause. `wait:N` sleeps N seconds; `hold:KEY:N` holds a key for N seconds with auto-repeat.
"""
import fcntl, os, struct, sys, time

EV_SYN, EV_KEY = 0, 1
KEYS = {"up": 103, "down": 108, "left": 105, "right": 106, "ok": 28, "back": 158, "home": 172, "menu": 139, "info": 358,
        "playpause": 164, "red": 398, "green": 399, "yellow": 400, "blue": 401, "play": 207, "pause": 119, "stop": 166,
        "chup": 402, "chdown": 403, "volup": 115, "voldown": 114, "mute": 113,
        "photos": 421,
        # The rest of the remote: transport, guide, search, subtitles, audio, paging and the number keys.
        "rewind": 168, "fastforward": 208, "next": 163, "previous": 165, "guide": 365, "search": 217, "subtitles": 370,
        "audio": 392, "pageup": 104, "pagedown": 109,
        "0": 11, "1": 2, "2": 3, "3": 4, "4": 5, "5": 6, "6": 7, "7": 8, "8": 9, "9": 10}  # 421 has no action: the tester must still list it
# ioctl numbers from <linux/uinput.h>
UI_SET_EVBIT, UI_SET_KEYBIT = 0x40045564, 0x40045565
UI_DEV_SETUP, UI_DEV_CREATE, UI_DEV_DESTROY = 0x405C5503, 0x5501, 0x5502
NAME = "MDE TV test remote"


def emit(fd, etype, code, value):
    os.write(fd, struct.pack("llHHi", 0, 0, etype, code, value))


class Remote:
    """One virtual remote. Use as a context manager; `press("down")` sends a key down and up."""

    def __init__(self):
        self.fd = None

    def __enter__(self):
        self.fd = os.open("/dev/uinput", os.O_WRONLY | os.O_NONBLOCK)
        fcntl.ioctl(self.fd, UI_SET_EVBIT, EV_KEY)
        for code in KEYS.values():
            fcntl.ioctl(self.fd, UI_SET_KEYBIT, code)
        # struct uinput_setup { struct input_id {bustype,vendor,product,version}; char name[80]; __u32 ff_effects_max; }
        fcntl.ioctl(self.fd, UI_DEV_SETUP, struct.pack("HHHH80sI", 3, 0x1234, 0x5678, 1, NAME.encode(), 0))
        fcntl.ioctl(self.fd, UI_DEV_CREATE)
        return self

    def press(self, key, gap=0.45):
        code = KEYS[key]
        emit(self.fd, EV_KEY, code, 1); emit(self.fd, EV_SYN, 0, 0)
        time.sleep(0.06)
        emit(self.fd, EV_KEY, code, 0); emit(self.fd, EV_SYN, 0, 0)
        time.sleep(gap)

    def hold(self, key, secs):
        """Key down, auto-repeat like a real remote, then up after `secs` seconds."""
        code = KEYS[key]
        emit(self.fd, EV_KEY, code, 1); emit(self.fd, EV_SYN, 0, 0)
        end = time.time() + secs
        while time.time() < end:
            time.sleep(0.1)
            emit(self.fd, EV_KEY, code, 2); emit(self.fd, EV_SYN, 0, 0)
        emit(self.fd, EV_KEY, code, 0); emit(self.fd, EV_SYN, 0, 0)
        time.sleep(0.45)

    def __exit__(self, *exc):
        try:
            fcntl.ioctl(self.fd, UI_DEV_DESTROY)
        finally:
            os.close(self.fd)


def main():
    args = sys.argv[1:]
    settle = 8.0
    if args[:1] == ["--settle"]:
        settle = float(args[1])
        args = args[2:]
    with Remote() as r:
        time.sleep(settle)  # the reader rescans every 3 s
        for tok in args:
            if tok.startswith("wait:"):
                time.sleep(float(tok[5:]))
            elif tok.startswith("hold:"):
                _, k, secs = tok.split(":")
                r.hold(k, float(secs))
            else:
                r.press(tok)
        time.sleep(0.5)


if __name__ == "__main__":
    main()
