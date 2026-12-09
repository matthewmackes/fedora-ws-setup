#!/usr/bin/env python3
"""Build the nature library that plays between media: short, hi-def (720p or better), public-domain / CC0 nature footage
with a quiet music bed instead of the original sound.

Footage: NASA (public domain) and Wikimedia Commons (files licensed Public domain or CC0) need no key. With a free
PIXABAY_API_KEY and/or PEXELS_API_KEY in the environment it also fetches the most popular hi-def nature videos from
those sites (their licences need no credit). The archive's old public-domain films are not used: they are SD. Footage is
fetched onto the TV itself, never shipped in the repo. Music: the bundled track (data/mde-tv/music, installed to /usr/share/mde-tv/music) or tracks you drop into
DIR/music; with none, a soft pad synthesised with ffmpeg. --rescore swaps the sound of clips already built. Each clip is trimmed to 15-45 s, scaled to at most 1080p, given
fades, loudness-levelled (-26 LUFS, below programme level) and written as H.264/AAC.

Writes DIR/<id>.mp4, DIR/music/ and DIR/index.json ([{id, title, seconds, file, source, licence, url}]). Safe to run again:
it keeps what it has and tops up to --count, stopping at --max-gb.

    fetch-nature.py [--dir /var/lib/mde-media/nature] [--count 60] [--max-gb 5] [--dry-run]
Needs ffmpeg and ffprobe.
"""
import argparse, json, os, random, re, subprocess, sys, tempfile, time, urllib.parse, urllib.request

UA = "MDELeanback/2026 (nature clip fetcher)"
IA_SEARCH = "https://archive.org/advancedsearch.php"
IA_META = "https://archive.org/metadata/"
IA_DL = "https://archive.org/download/"
COMMONS = "https://commons.wikimedia.org/w/api.php"
MIN_H = 720
FREE = re.compile(r"(publicdomain|/zero/|cc0)", re.I)


def get(url, timeout=40):
    req = urllib.request.Request(url, headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return r.read()


def getj(url):
    return json.loads(get(url))


def download(url, dest, limit_mb=400):
    req = urllib.request.Request(urllib.parse.quote(url, safe=":/?&=%~"), headers={"User-Agent": UA})
    with urllib.request.urlopen(req, timeout=60) as r, open(dest, "wb") as f:
        n = 0
        while chunk := r.read(1 << 20):
            f.write(chunk)
            n += 1
            if n > limit_mb:
                raise RuntimeError("file too large")


def probe(path):
    out = subprocess.run(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=height:format=duration",
                          "-of", "json", path], capture_output=True, text=True)
    j = json.loads(out.stdout or "{}")
    return float(j.get("format", {}).get("duration") or 0), int((j.get("streams") or [{}])[0].get("height") or 0)


def slug(t):
    return re.sub(r"[^a-z0-9]+", "-", t.lower()).strip("-")[:40] or "clip"


# ------------------------------------------------------------------ candidates: (id, title, url, source, licence, page)
TALK = re.compile(r"(expert|asked|we asked|live|episode|briefing|interview|conference|news|press|explained|how (can|do|to)|what is|animation|simulation|launch|mission|rocket|crew|astronaut|test|police|warning|protect|combat|resistance|safety|health|virus|covid|vaccin|patient|hospital|lecture|speech|demo|tutorial|logo|intro)", re.I)
GOOD = re.compile(r"(earth views|views from|from the (international )?space station|time-?lapse|earth at night|hdev|aurora over|northern lights over)", re.I)
QUERIES = ["nature", "waterfall", "forest", "ocean waves", "mountains", "aurora", "wildlife", "river", "sunrise landscape", "coral reef"]


def nasa_footage(want):
    """NASA media is public domain: Earth, aurora, ocean and wildlife footage, no key needed."""
    for term in ("earth views", "iss earth hd", "time-lapse earth", "earth at night", "aurora from space"):
        try:
            items = getj("https://images-api.nasa.gov/search?" + urllib.parse.urlencode({"q": term, "media_type": "video"}))["collection"]["items"]
        except Exception:
            continue
        for it in items[:want]:
            d = it["data"][0]
            t = d.get("title", "")
            if TALK.search(t) or not GOOD.search(t):  # explainers and interviews show people: take scenery titles only
                continue
            try:
                assets = [h["href"] for h in getj("https://images-api.nasa.gov/asset/" + urllib.parse.quote(d["nasa_id"]))["collection"]["items"]]
            except Exception:
                continue
            vids = [h for h in assets if h.lower().endswith(".mp4") and "~orig" in h.lower()] or [h for h in assets if h.lower().endswith("~large.mp4")]
            if vids:
                yield ("nasa-" + slug(d["nasa_id"]), d.get("title", d["nasa_id"])[:80], vids[0].replace("http://", "https://"), "NASA", "Public domain",
                       "https://images.nasa.gov/details/" + urllib.parse.quote(d["nasa_id"]))


def pixabay_footage(want):
    """Optional: set PIXABAY_API_KEY (free). Pixabay licence: no credit needed. Most popular first."""
    key = os.environ.get("PIXABAY_API_KEY")
    for term in QUERIES if key else []:
        try:
            hits = getj("https://pixabay.com/api/videos/?" + urllib.parse.urlencode({"key": key, "q": term, "per_page": 30, "order": "popular", "safesearch": "true"}))["hits"]
        except Exception:
            continue
        for h in hits:
            best = max(h["videos"].values(), key=lambda v: v.get("height", 0))
            if best.get("height", 0) >= MIN_H and best.get("url"):
                yield ("px-%s" % h["id"], (h.get("tags") or term).split(",")[0].strip().title()[:80], best["url"], "Pixabay", "Pixabay licence", h.get("pageURL", ""))


def pexels_footage(want):
    """Optional: set PEXELS_API_KEY (free). Pexels licence: no credit needed."""
    key = os.environ.get("PEXELS_API_KEY")
    for term in QUERIES if key else []:
        try:
            req = urllib.request.Request("https://api.pexels.com/videos/search?" + urllib.parse.urlencode({"query": term, "per_page": 30, "orientation": "landscape", "size": "large"}),
                                         headers={"User-Agent": UA, "Authorization": key})
            vids = json.loads(urllib.request.urlopen(req, timeout=40).read())["videos"]
        except Exception:
            continue
        for v in vids:
            fs = [f for f in v["video_files"] if f.get("file_type") == "video/mp4" and 720 <= int(f.get("height") or 0) <= 2160]
            fs.sort(key=lambda f: -int(f["height"]))
            if fs and 12 <= v.get("duration", 0):
                yield ("pe-%s" % v["id"], (term.title() + " " + str(v["id"])), fs[0]["link"], "Pexels", "Pexels licence", v.get("url", ""))


def commons_footage(want):
    for cat in ("Category:Videos of nature", "Category:Videos of landscapes", "Category:Videos of waterfalls", "Category:Videos of animals"):
        url = COMMONS + "?" + urllib.parse.urlencode({
            "action": "query", "format": "json", "generator": "categorymembers", "gcmtitle": cat, "gcmtype": "file", "gcmlimit": want * 3,
            "prop": "videoinfo|imageinfo", "viprop": "derivatives|url|size", "iiprop": "extmetadata|url|size", "iiextmetadatafilter": "LicenseShortName"})
        try:
            pages = getj(url).get("query", {}).get("pages", {})
        except Exception:
            continue
        for p in pages.values():
            ii = (p.get("imageinfo") or [{}])[0]
            lic = ii.get("extmetadata", {}).get("LicenseShortName", {}).get("value", "")
            if not re.match(r"(public domain|cc0|pd)", lic, re.I):
                continue
            vi = (p.get("videoinfo") or [{}])[0]
            ders = [d for d in vi.get("derivatives", []) if d.get("type", "").startswith("video/mp4") and int(d.get("height") or 0) >= MIN_H]
            ders.sort(key=lambda d: -int(d.get("height") or 0))
            src = ders[0]["src"] if ders else (vi.get("url") if int(vi.get("height") or 0) >= MIN_H else None)
            if src:
                yield ("wc-" + slug(re.sub(r"\.\w+$", "", p["title"].split(":", 1)[-1])), re.sub(r"\.\w+$", "", p["title"].split(":", 1)[-1]).replace("_", " ")[:80], src,
                       "Wikimedia Commons", lic, "https://commons.wikimedia.org/wiki/" + urllib.parse.quote(p["title"].replace(" ", "_")))


# ------------------------------------------------------------------ music bed
def music_beds(dir_):
    """The track(s) for the music bed: DIR/music, then the installed /usr/share/mde-tv/music, then the copy in the source tree.
    With none of those, a synthesised pad is used instead."""
    here = os.path.dirname(os.path.abspath(__file__))
    for d in (os.path.join(dir_, "music"), "/usr/share/mde-tv/music", os.path.join(here, "..", "data", "mde-tv", "music")):
        if os.path.isdir(d):
            found = [os.path.join(d, f) for f in sorted(os.listdir(d)) if f.lower().endswith((".mp3", ".ogg", ".flac", ".wav", ".m4a"))]
            if found:
                return found
    return []


# A soft, slowly breathing A-major-ish pad made with ffmpeg itself (no third-party music, so nothing to license).
PAD = ("aevalsrc='0.09*sin(2*PI*110*t)+0.06*sin(2*PI*164.81*t)*(0.7+0.3*sin(2*PI*0.07*t))+0.05*sin(2*PI*220*t)"
       "+0.04*sin(2*PI*277.18*t)*(0.6+0.4*sin(2*PI*0.11*t))+0.03*sin(2*PI*329.63*t)*(0.5+0.5*sin(2*PI*0.05*t))':s=44100:d={d},aecho=0.8:0.7:400|700:0.4|0.25")


def render(src, dest, dur, beds, rng):
    """Trim to `dur` seconds from the middle-ish of the footage, swap the sound for a music bed, level, fade."""
    total, _ = probe(src)
    start = max(0.0, rng.uniform(0, max(0.0, total - dur))) if total > dur else 0.0
    dur = min(dur, total - start) if total else dur
    cmd = ["ffmpeg", "-y", "-loglevel", "error", "-ss", f"{start:.2f}", "-t", f"{dur:.2f}", "-i", src]
    if beds:
        bed = rng.choice(beds)
        btotal, _ = probe(bed)
        cmd += ["-ss", f"{rng.uniform(0, max(0.0, btotal - dur - 1)):.2f}", "-t", f"{dur:.2f}", "-i", bed]
    else:
        cmd += ["-f", "lavfi", "-i", PAD.format(d=f"{dur:.2f}")]
    cmd += ["-map", "0:v:0", "-map", "1:a:0", "-vf", "scale='min(1920,iw)':-2:flags=lanczos,fps=30,format=yuv420p," + f"fade=t=in:d=0.6,fade=t=out:st={dur - 0.6:.2f}:d=0.6",
            "-af", f"loudnorm=I=-26:TP=-3:LRA=7,afade=t=in:d=1.2,afade=t=out:st={dur - 1.5:.2f}:d=1.5",
            "-c:v", "libx264", "-preset", "medium", "-crf", "23", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", "-t", f"{dur:.2f}", dest]
    subprocess.run(cmd, check=True)
    return dur


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--dir", default="/var/lib/mde-media/nature")
    ap.add_argument("--count", type=int, default=60)
    ap.add_argument("--max-gb", type=float, default=5.0)
    ap.add_argument("--dry-run", action="store_true", help="list what would be fetched")
    ap.add_argument("--rescore", action="store_true", help="replace the sound of the clips already in the library with the music bed, then stop")
    a = ap.parse_args()
    for tool in ("ffmpeg", "ffprobe"):
        if subprocess.run(["which", tool], capture_output=True).returncode:
            sys.exit(f"{tool} is required")
    os.makedirs(a.dir, exist_ok=True)
    idx_path = os.path.join(a.dir, "index.json")
    index = json.load(open(idx_path)) if os.path.exists(idx_path) else []
    index = [c for c in index if os.path.isfile(os.path.join(a.dir, c["file"]))]
    have = {c["id"] for c in index}
    rng = random.Random()
    beds = [] if a.dry_run else music_beds(a.dir)
    if a.rescore:
        if not beds:
            sys.exit("no music track found (put one in DIR/music or /usr/share/mde-tv/music)")
        for c in index:
            path = os.path.join(a.dir, c["file"])
            dur, _ = probe(path)
            bed = rng.choice(beds)
            btotal, _ = probe(bed)
            tmp = path + ".new.mp4"
            subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-i", path, "-ss", f"{rng.uniform(0, max(0.0, btotal - dur - 1)):.2f}", "-t", f"{dur:.2f}", "-i", bed,
                            "-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-af", f"loudnorm=I=-26:TP=-3:LRA=7,afade=t=in:d=1.2,afade=t=out:st={max(0.0, dur - 1.5):.2f}:d=1.5",
                            "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart", "-t", f"{dur:.2f}", tmp], check=True)
            os.replace(tmp, path)
            print("rescored", c["title"], flush=True)
        print(f"{len(index)} clips rescored")
        return

    def used_gb():
        return sum(os.path.getsize(os.path.join(a.dir, c["file"])) for c in index) / 1e9

    def save():
        json.dump(index, open(idx_path, "w"), indent=1)

    cands = []
    for src in (nasa_footage, commons_footage, pixabay_footage, pexels_footage):
        cands += list(src(a.count))
    rng.shuffle(cands)
    cands = [c for c in cands if not TALK.search(c[1])]
    for cid, title, url, source, lic, page in cands:
        if len(index) >= a.count or used_gb() >= a.max_gb:
            break
        if cid in have:
            continue
        if a.dry_run:
            print(f"would fetch {title} [{source}, {lic}] {url}")
            continue
        with tempfile.TemporaryDirectory() as td:
            raw = os.path.join(td, "raw" + os.path.splitext(urllib.parse.urlparse(url).path)[1])
            try:
                download(url, raw)
                total, height = probe(raw)
                if height < MIN_H or total < 12:
                    print("skip (too small/short):", title)
                    continue
                dur = render(raw, os.path.join(a.dir, cid + ".mp4"), rng.uniform(15, min(45, total)), beds, rng)
            except Exception as e:
                print("skip", title, "-", e, file=sys.stderr)
                continue
        index.append({"id": cid, "title": title, "seconds": round(dur, 1), "file": cid + ".mp4", "source": source, "licence": lic, "url": page})
        have.add(cid)
        save()
        print(f"{len(index)}/{a.count} {title} ({dur:.0f}s)", flush=True)
        time.sleep(2)
    save()
    print(f"{len(index)} clips, {used_gb():.2f} GB in {a.dir}")


if __name__ == "__main__":
    main()
