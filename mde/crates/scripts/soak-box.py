#!/usr/bin/env python3
"""Soak the running mde-leanback with random remote key presses (no OK, so nothing can power the box off) and report whether it
stayed up, how its memory moved and what the CPU did. Run as root on the box:  python3 soak-box.py [presses] [seed]"""
import importlib.util, os, pwd, random, subprocess, sys, time

HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("fake_remote", os.path.join(HERE, "fake-remote.py"))
fr = importlib.util.module_from_spec(spec); spec.loader.exec_module(fr)

N = int(sys.argv[1]) if len(sys.argv) > 1 else 400
random.seed(int(sys.argv[2]) if len(sys.argv) > 2 else 7)
UID = pwd.getpwnam("leanback").pw_uid
KEYS = ["up", "down", "left", "right", "back", "home", "menu", "info", "red", "green", "yellow", "blue", "play", "pause", "stop"]


def pid():
    r = subprocess.run(["pgrep", "-u", str(UID), "-x", "mde-leanback"], capture_output=True, text=True).stdout.split()
    return int(r[0]) if r else None


def rss(p):
    for l in open(f"/proc/{p}/status"):
        if l.startswith("VmRSS"):
            return int(l.split()[1])


def cpu_ticks(p):
    f = open(f"/proc/{p}/stat").read().rsplit(")", 1)[1].split()
    return int(f[11]) + int(f[12])


p0 = pid()
assert p0, "mde-leanback is not running"
r0, c0, t0 = rss(p0), cpu_ticks(p0), time.time()
with fr.Remote() as r:
    time.sleep(1.5)
    for i in range(N):
        r.press(random.choice(KEYS))
        time.sleep(0.04)
        if i % 100 == 99:
            print(f"  {i+1} presses, rss {rss(p0)} kB", flush=True)
time.sleep(2)
p1 = pid()
dt = time.time() - t0
print(f"pid {p0} -> {p1} ({'same process, no crash' if p0 == p1 else 'RESTARTED'})")
if p1:
    hz = os.sysconf("SC_CLK_TCK")
    print(f"rss {r0} kB -> {rss(p1)} kB ({rss(p1) - r0:+d} kB); mean CPU while typing {(cpu_ticks(p1) - c0) / hz / dt * 100:.1f}% of one core over {dt:.0f}s")
sys.exit(0 if p0 == p1 else 1)
