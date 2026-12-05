#!/usr/bin/env python3
"""Fetch a library of classic commercials for the set-top to play while a video is loading or buffering.

Source: the Prelinger Archives collection on the Internet Archive (ephemeral films, licence "public domain"). Only items that
are short (30 s - 150 s) are taken, one small H.264 MP4 each. Files and an index.json go to the target directory; the script is
safe to run again (it keeps what it has and tops up to --count).

    fetch-commercials.py [--dir /var/lib/mde-media/commercials] [--count 80]
"""
import argparse, json, os, re, sys, time, urllib.parse, urllib.request

UA = "MDELeanback/2026 (classic commercials fetcher)"
SEARCH = "https://archive.org/advancedsearch.php"
META = "https://archive.org/metadata/"
DL = "https://archive.org/download/"


def get(url, timeout=40):
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


def seconds(text):
    """'0:01:00', '00:00:30', '1:00', '30 sec' -> seconds, or None."""
    if not text:
        return None
    t = str(text).strip().lower()
    m = re.fullmatch(r"(?:(\d+):)?(\d+):(\d+)", t)
    if m:
        h, mi, s = (int(m.group(1) or 0), int(m.group(2)), int(m.group(3)))
        return h * 3600 + mi * 60 + s
    m = re.fullmatch(r"(\d+(?:\.\d+)?)\s*(?:sec|secs|s|seconds)?", t)
    return int(float(m.group(1))) if m else None


def candidates():
    q = "collection:prelinger AND (subject:commercials OR subject:advertising OR title:commercial) AND mediatype:movies"
    params = {"q": q, "fl[]": ["identifier", "title", "runtime", "licenseurl"], "rows": 500, "output": "json"}
    url = SEARCH + "?" + urllib.parse.urlencode(params, doseq=True)
    docs = json.loads(get(url))["response"]["docs"]
    out = []
    for d in docs:
        secs = seconds(d.get("runtime"))
        title = d.get("title") or d["identifier"]
        if secs is None or not (20 <= secs <= 150):
            continue
        if re.search(r"\bnews\b|part (i|ii|iii|\d)\b", title, re.I):
            continue
        if "publicdomain" not in (d.get("licenseurl") or ""):
            continue
        out.append({"id": d["identifier"], "title": title, "seconds": secs})
    return out


def pick_file(identifier):
    """The smallest H.264 MP4 of an item (its derivative), as (name, size)."""
    meta = json.loads(get(META + urllib.parse.quote(identifier)))
    best = None
    for f in meta.get("files", []):
        name = f.get("name", "")
        if not name.lower().endswith(".mp4"):
            continue
        size = int(f.get("size") or 0)
        if size <= 0 or size > 60_000_000:
            continue
        if best is None or size < best[1]:
            best = (name, size)
    return best


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", default="/var/lib/mde-media/commercials")
    ap.add_argument("--count", type=int, default=80)
    a = ap.parse_args()
    os.makedirs(a.dir, exist_ok=True)
    index_path = os.path.join(a.dir, "index.json")
    index = json.load(open(index_path)) if os.path.exists(index_path) else []
    have = {e["id"] for e in index if os.path.exists(os.path.join(a.dir, e["file"]))}
    index = [e for e in index if e["id"] in have]
    cands = [c for c in candidates() if c["id"] not in have]
    print(f"{len(have)} already here, {len(cands)} candidates", flush=True)
    for c in cands:
        if len(index) >= a.count:
            break
        try:
            picked = pick_file(c["id"])
            if not picked:
                continue
            name, size = picked
            dest = f"{c['id']}.mp4"
            tmp = os.path.join(a.dir, dest + ".part")
            data = get(DL + urllib.parse.quote(c["id"]) + "/" + urllib.parse.quote(name), timeout=120)
            if len(data) < 20_000:
                continue
            open(tmp, "wb").write(data)
            os.replace(tmp, os.path.join(a.dir, dest))
            index.append({"id": c["id"], "title": c["title"], "seconds": c["seconds"], "file": dest, "bytes": len(data),
                          "source": "https://archive.org/details/" + c["id"], "licence": "Public domain (Prelinger Archives)"})
            json.dump(index, open(index_path, "w"), indent=1)
            print(f"  {len(index):3d}  {c['seconds']:4d}s  {len(data)//1024:6d} KiB  {c['title'][:60]}", flush=True)
            time.sleep(0.3)
        except Exception as e:
            print("  skip", c["id"], e, file=sys.stderr)
    print(f"done: {len(index)} commercials in {a.dir}")


if __name__ == "__main__":
    main()
