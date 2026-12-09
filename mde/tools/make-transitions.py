#!/usr/bin/env python3
"""Make the retro "MBO, Mackes Box Office" transition set with ffmpeg: the station ident (other kinds are still available with --kinds, but the app no longer plays them).

Each clip is 1280x720, 30 fps: a coloured slide with scanlines and noise, text that slides in, and a simple synth tone, with the
loudness evened out. Writes <out>/<kind>/<id>.mp4 and <out>/index.json ([{id, kind, title, seconds, file}]).

    make-transitions.py --out DIR [--per-kind 20]
"""
import argparse, json, os, subprocess, sys

def _font():
    if os.environ.get("MBO_FONT"):
        return os.environ["MBO_FONT"]
    try:  # IBM Plex Mono Bold (installed by the MDE_Leanback profile), else whatever fontconfig calls monospace bold
        for pat in ("IBM Plex Mono:bold", "monospace:bold"):
            r = subprocess.run(["fc-match", "-f", "%{file}", pat], capture_output=True, text=True)
            if r.returncode == 0 and r.stdout:
                return r.stdout
    except OSError:
        pass
    return ""


FONT = _font()
# background, text, accent
PALETTES = [
    ("0x1b2a6b", "0xfff3c4", "0xff9a1f"), ("0x6b1b1b", "0xffe9d6", "0xf1c21b"), ("0x0e4d3a", "0xeafff4", "0xff6f91"),
    ("0x3a1b6b", "0xf4e9ff", "0x42d6ff"), ("0x222222", "0xffffff", "0xff4d4d"), ("0x7a4a12", "0xfff1d6", "0x2fd3a0"),
    ("0x0b3a5c", "0xe6f6ff", "0xffc83d"), ("0x5c0b3a", "0xffe6f3", "0x7ad7ff"), ("0x2c2c0b", "0xfffbd0", "0xff7a3d"),
    ("0x0b2c2c", "0xd8fffb", "0xffd23d"),
]
LINES = {
    "ident": [("MBO", "MACKES BOX OFFICE"), ("MBO", "YOUR CHANNEL FOR EVERYTHING"), ("MBO", "THE LIVING ROOM NETWORK"), ("MBO", "STATION IDENTIFICATION"),
              ("MBO", "FAMILY ENTERTAINMENT"), ("MBO", "TUNED IN"), ("MBO", "BROADCASTING FROM HOME"), ("MBO", "ALL DAY ALL NIGHT"),
              ("MBO", "WATCH LISTEN ENJOY"), ("MBO", "THIS IS MBO")],
    "bumper": [("WE WILL BE RIGHT BACK", "MBO"), ("NOW BACK TO YOUR PROGRAM", "MBO"), ("STAY TUNED", "MBO"), ("PLEASE STAND BY", "MBO"),
               ("A WORD FROM OUR SPONSORS", "MBO"), ("BACK AFTER THIS", "MBO"), ("THANKS FOR WATCHING", "MBO"), ("YOUR SHOW RETURNS", "MBO"),
               ("ONE MOMENT PLEASE", "MBO"), ("STILL TO COME", "MBO")],
    "interstitial": [("COMING UP ON MBO", "STAY WITH US"), ("STATION BREAK", "MBO"), ("A MESSAGE FROM MBO", "WE INTERRUPT"), ("TONIGHT ON MBO", "DONT GO AWAY"),
                     ("MBO PRESENTS", "A SPECIAL FEATURE"), ("THE MBO REPORT", "ALL THE TIME"), ("IN OTHER NEWS", "MBO"), ("TIME CHECK", "MBO"),
                     ("THE MBO MOVIE HOUR", "COMING SOON"), ("MBO FAMILY CORNER", "SIT BACK")],
    "eyecatch": [("MBO", "BREAK"), ("MBO", "SEE YOU SOON"), ("MBO", "INTERMISSION"), ("MBO", "HALFWAY"), ("MBO", "ONE MORE THING"),
                 ("MBO", "HOLD ON"), ("MBO", "NEXT UP"), ("MBO", "PAUSE"), ("MBO", "BE RIGHT BACK"), ("MBO", "THE NEXT PART")],
    "stinger": [("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", ""), ("MBO", "")],
}
SECONDS = {"ident": 5.0, "bumper": 6.0, "interstitial": 12.0, "eyecatch": 4.0, "stinger": 1.5}


def clip(kind, n, out_dir):
    i = n % 10
    bg, fg, acc = PALETTES[(n + {"ident": 0, "bumper": 3, "interstitial": 5, "eyecatch": 7, "stinger": 2}[kind]) % len(PALETTES)]
    head, sub = LINES[kind][i]
    dur = SECONDS[kind] + (n // 10) * (1.0 if kind != "stinger" else 0.5)
    size = int(min(150, 1100 / (max(len(head), 1) * 0.62))) if kind != "stinger" else 220
    slide = "x=(w-text_w)/2+pow(1-min(t/0.45\\,1)\\,2)*w"
    vf = [
        f"drawbox=x=0:y=ih*0.80:w=iw:h=ih*0.2:color={acc}@0.9:t=fill",
        f"drawtext=fontfile={FONT}:text={head}:fontsize={size}:fontcolor={fg}:{slide}:y=(h-text_h)/2-40",
    ]
    if sub:
        vf.append(f"drawtext=fontfile={FONT}:text={sub}:fontsize=46:fontcolor={bg}:x=(w-text_w)/2:y=h*0.80+((h*0.2-text_h)/2)")
    if kind == "stinger":
        vf.append(f"drawbox=x=iw*min(t/{dur}\\,1)-iw*0.15:y=0:w=iw*0.15:h=ih:color={acc}:t=fill")
    # scanlines and film noise for the retro broadcast look
    vf.append("drawgrid=w=0:h=6:t=1:c=black@0.18")
    vf.append("noise=alls=12:allf=t")
    vf.append(f"fade=t=in:st=0:d=0.2,fade=t=out:st={dur - 0.3:.2f}:d=0.3")
    f0 = 330 + 40 * (n % 7)
    tone = {
        "ident": f"0.30*sin(2*PI*{f0}*t)*lt(t,0.5)+0.30*sin(2*PI*{f0 * 1.5:.0f}*t)*gte(t,0.5)*lt(t,1.6)",
        "bumper": f"0.25*sin(2*PI*{f0}*t)*lt(mod(t,1.5),0.25)+0.25*sin(2*PI*{f0 * 1.25:.0f}*t)*gte(mod(t,1.5),0.75)*lt(mod(t,1.5),1.0)",
        "interstitial": f"0.22*sin(2*PI*{f0}*t)*lt(mod(t,2),0.2)+0.18*sin(2*PI*{f0 * 2}*t)*gte(mod(t,2),1)*lt(mod(t,2),1.15)",
        "eyecatch": f"0.30*sin(2*PI*({f0}+700*t)*t)*lt(t,1.2)",
        "stinger": f"0.30*sin(2*PI*({f0}+1800*t)*t)",
    }[kind]
    path_dir = os.path.join(out_dir, kind)
    os.makedirs(path_dir, exist_ok=True)
    cid = f"{kind}-{n + 1:02d}"
    path = os.path.join(path_dir, cid + ".mp4")
    cmd = ["ffmpeg", "-y", "-loglevel", "error", "-f", "lavfi", "-i", f"color=c={bg}:s=1280x720:r=30:d={dur}",
           "-f", "lavfi", "-i", f"aevalsrc='{tone}':s=44100:d={dur}", "-vf", ",".join(vf),
           "-af", f"afade=t=out:st={dur - 0.2:.2f}:d=0.2,loudnorm=I=-24:TP=-3:LRA=7",
           "-c:v", "libx264", "-preset", "veryfast", "-crf", "28", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k", "-t", str(dur), path]
    subprocess.run(cmd, check=True)
    title = f"{head.title()}" + (f" - {sub.title()}" if sub and kind in ("ident", "interstitial") else "")
    return {"id": cid, "kind": kind, "title": title, "seconds": dur, "file": f"{kind}/{cid}.mp4"}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--per-kind", type=int, default=10)
    ap.add_argument("--kinds", default="ident", help="comma list; the app plays only 'ident' between media now")
    a = ap.parse_args()
    if not os.path.exists(FONT):
        sys.exit(f"font not found: {FONT} (set MBO_FONT)")
    index = []
    for kind in [k for k in SECONDS if k in a.kinds.split(",")]:
        for n in range(a.per_kind):
            index.append(clip(kind, n, a.out))
        print(kind, "done", flush=True)
    with open(os.path.join(a.out, "index.json"), "w") as f:
        json.dump(index, f, indent=1)
    print(f"{len(index)} clips in {a.out}")


if __name__ == "__main__":
    main()
