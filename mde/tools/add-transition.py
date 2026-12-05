#!/usr/bin/env python3
"""Add your own clips to the transition library (stingers, bumpers, idents, eyecatches, interstitials).

    add-transition.py --dir DIR --kind stinger [--title "Neon City"] [--keep-original] FILE [FILE ...]

Each file is re-encoded to 1280x720 / 30 fps with the loudness evened out (like the generated set) and written to
DIR/<kind>/<kind>-<name>.mp4, then listed in DIR/index.json. With --keep-original the untouched file is added as well, titled
"(original)". Existing entries are kept; running it again for the same file replaces its entry.
"""
import argparse, json, os, re, shutil, subprocess, sys

KINDS = ("ident", "bumper", "interstitial", "eyecatch", "stinger")


def seconds(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path], capture_output=True, text=True, check=True)
    return round(float(out.stdout.strip()), 2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", required=True)
    ap.add_argument("--kind", required=True, choices=KINDS)
    ap.add_argument("--title")
    ap.add_argument("--keep-original", action="store_true")
    ap.add_argument("files", nargs="+")
    a = ap.parse_args()
    index_path = os.path.join(a.dir, "index.json")
    index = json.load(open(index_path)) if os.path.exists(index_path) else []
    os.makedirs(os.path.join(a.dir, a.kind), exist_ok=True)
    for f in a.files:
        base = re.sub(r"[^a-z0-9]+", "-", os.path.splitext(os.path.basename(f))[0].lower()).strip("-")[:40]
        title = a.title or base.replace("-", " ").title()
        cid = f"{a.kind}-{base}"
        dest = os.path.join(a.dir, a.kind, cid + ".mp4")
        subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-i", f, "-vf", "scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:(ow-iw)/2:(oh-ih)/2",
                        "-af", "loudnorm=I=-24:TP=-3:LRA=7", "-c:v", "libx264", "-preset", "veryfast", "-crf", "26", "-pix_fmt", "yuv420p", "-r", "30",
                        "-c:a", "aac", "-b:a", "96k", dest], check=True)
        entries = [(cid, title, dest)]
        if a.keep_original:
            odest = os.path.join(a.dir, a.kind, cid + "-original.mp4")
            shutil.copyfile(f, odest)
            entries.append((cid + "-original", title + " (original)", odest))
        for eid, etitle, path in entries:
            index = [e for e in index if e["id"] != eid]
            index.append({"id": eid, "kind": a.kind, "title": etitle, "seconds": seconds(path), "file": os.path.relpath(path, a.dir)})
            print("added", eid)
    json.dump(index, open(index_path, "w"), indent=1)


if __name__ == "__main__":
    main()
