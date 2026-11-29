#!/usr/bin/env python3
"""Build detailed Lake Erie and Lake Ontario outlines for WNY Now (W968): data/cameras/lakes.json.

Source: OpenStreetMap (c) contributors, ODbL, through the Overpass API: the shoreline ways of the two
lake relations. The pieces are clipped to the working box, closed with its edges, turned into faces
with shapely, and the faces holding a point known to be open water are kept (islands become holes).
The old Natural Earth outlines (water.json) were about 1 km coarse; these follow the shore to about
20 m, which matters at the 5 and 10 mile zooms on a TV.

Needs: python3 with shapely. Network (first run; the raw reply is cached).
Run: python3 tools/build_lakes.py [--cache DIR]
"""
import json
import os
import sys
import time
import urllib.parse
import urllib.request

from shapely.geometry import LineString, Point, box
from shapely.ops import polygonize, unary_union

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "data", "cameras", "lakes.json")
UA = "neighbourhood-video map data build script"
CACHE = sys.argv[sys.argv.index("--cache") + 1] if "--cache" in sys.argv else "/tmp"

# Query a little wider than the working box so every shoreline piece runs past the box edge.
QUERY_BBOX = (42.0, -80.3, 43.8, -77.3)  # south, west, north, east
WORK = box(-80.15, 42.15, -77.45, 43.65)  # lon/lat
PROBES = {"Lake Erie": Point(-79.40, 42.50), "Lake Ontario": Point(-78.50, 43.60)}
SIMPLIFY = 0.00015  # degrees, about 15-20 m


def overpass(query, cache_name):
    """POST an Overpass query, cache the reply, retry with growing waits when the public server is busy."""
    path = os.path.join(CACHE, cache_name)
    if not os.path.exists(path):
        wait = 30
        for attempt in range(5):
            req = urllib.request.Request("https://overpass-api.de/api/interpreter", data=urllib.parse.urlencode({"data": query}).encode(), headers={"User-Agent": UA})
            try:
                with urllib.request.urlopen(req, timeout=200) as r:
                    body = r.read()
                json.loads(body)  # a busy server answers 200/502 with text, not JSON
                open(path, "wb").write(body)
                break
            except Exception as e:  # noqa: BLE001
                print("overpass busy or failed (%s); waiting %d s" % (e, wait))
                time.sleep(wait)
                wait *= 2
        else:
            raise SystemExit("Overpass did not answer")
    return json.load(open(path))


def fetch():
    q = '[out:json][timeout:150];(relation["natural"="water"]["name"="Lake Erie"];relation["natural"="water"]["name"="Lake Ontario"];);out geom(%s,%s,%s,%s);' % QUERY_BBOX
    return overpass(q, "osm_lakes_raw.json")


def river_lines():
    """The Niagara River centreline ways, merged and clipped to the working box."""
    from shapely.ops import linemerge

    d = overpass('[out:json][timeout:60];way["waterway"="river"]["name"="Niagara River"];out geom;', "osm_niagara_raw.json")
    parts = [LineString([(p["lon"], p["lat"]) for p in e["geometry"]]) for e in d["elements"] if len(e.get("geometry") or []) >= 2]
    merged = linemerge(parts)
    pieces = [merged] if merged.geom_type == "LineString" else list(merged.geoms)
    out = []
    for ln in pieces:
        c = ln.intersection(WORK)
        for g in ([c] if c.geom_type == "LineString" else getattr(c, "geoms", [])):
            if g.geom_type == "LineString" and g.length > 0.01:
                g = g.simplify(SIMPLIFY * 2, preserve_topology=True)
                out.append([[round(x, 5), round(y, 5)] for x, y in g.coords])
    return out


def main():
    lines = []
    for rel in fetch()["elements"]:
        for m in rel.get("members", []):
            # Nodes outside the query box come back as null: split the way at those gaps.
            run = []
            for p in (m.get("geometry") or []) + [None]:
                if p is None:
                    if len(run) >= 2:
                        lines.append(LineString(run))
                    run = []
                else:
                    run.append((p["lon"], p["lat"]))
    print(len(lines), "shoreline pieces")
    clipped = []
    for ln in lines:
        c = ln.intersection(WORK)
        if c.is_empty:
            continue
        clipped.extend([c] if c.geom_type == "LineString" else [g for g in c.geoms if g.geom_type == "LineString"])
    # Node the pieces together with the box edges, then build faces.
    noded = unary_union(clipped + [WORK.boundary])
    faces = list(polygonize(noded))
    print(len(faces), "faces")
    lakes = []
    for name, probe in PROBES.items():
        hit = [f for f in faces if f.contains(probe)]
        assert hit, f"{name}: no face holds the probe point; the shoreline pieces did not close"
        f = hit[0]
        g = f.simplify(SIMPLIFY, preserve_topology=True)
        rings = [[[round(x, 5), round(y, 5)] for x, y in g.exterior.coords]] + [[[round(x, 5), round(y, 5)] for x, y in r.coords] for r in g.interiors if r.length > 0.002]
        lakes.append({"name": name, "rings": rings})
        print(name, "exterior", len(rings[0]), "points,", len(rings) - 1, "islands")
    rivers = [{"name": "Niagara River", "line": ln} for ln in river_lines()]
    print(len(rivers), "Niagara River pieces,", sum(len(r["line"]) for r in rivers), "points")
    json.dump({"_note": "Lake Erie and Lake Ontario outlines and the Niagara River centreline: (c) OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright. Fetched via Overpass 2026-11-29, clipped to the area, simplified to about 20 m. Lake islands are extra rings (draw even-odd). The river is a centreline: draw it as a wide stroke.", "lakes": lakes, "rivers": rivers},
              open(OUT, "w"), separators=(",", ":"))
    print("lakes.json", os.path.getsize(OUT), "bytes")


if __name__ == "__main__":
    main()
