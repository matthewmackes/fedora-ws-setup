#!/usr/bin/env python3
"""Build the WNY Now highway skeleton (W969): data/cameras/highways.json.

Source: OpenStreetMap (c) contributors, ODbL, via the Overpass API: ways tagged highway=motorway or
highway=trunk in the working box (ramps are a different tag value and are left out). Ways are
grouped by their `ref` (I 90, I 190, I 290, I 990, NY 33, NY 400, NY 5, US 219, ...), clipped to the
box and simplified to about 30 m. Roads with no ref are dropped: the console shows named routes only.

Needs: python3 with shapely. Network (first run; the raw reply is cached).
Run: python3 tools/build_highways.py [--cache DIR]
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_lakes as lakes  # noqa: E402  (reuses the Overpass helper with its retry and cache)
from shapely.geometry import LineString  # noqa: E402

OUT = os.path.join(HERE, "..", "data", "cameras", "highways.json")
SIMPLIFY = 0.0003  # degrees, about 30 m
# A road is kept when its ref (first of a "a;b" list) starts with one of these.
KEEP = ("I ", "US ", "NY ")


def main():
    s, w, n, e = lakes.QUERY_BBOX
    q = '[out:json][timeout:120];way["highway"~"^(motorway|trunk)$"]["ref"](%s,%s,%s,%s);out tags geom;' % (s, w, n, e)
    data = lakes.overpass(q, "osm_highways_raw.json")
    by_ref = {}
    for el in data["elements"]:
        tags = el.get("tags", {})
        ref = tags.get("ref", "").split(";")[0].strip()
        if not ref.startswith(KEEP):
            continue
        geom = [(p["lon"], p["lat"]) for p in (el.get("geometry") or []) if p]
        if len(geom) < 2:
            continue
        rec = by_ref.setdefault(ref, {"ref": ref, "class": tags.get("highway", ""), "name": tags.get("name", ""), "lines": []})
        c = LineString(geom).intersection(lakes.WORK)
        for g in ([c] if c.geom_type == "LineString" else getattr(c, "geoms", [])):
            if g.geom_type == "LineString" and not g.is_empty:
                g = g.simplify(SIMPLIFY, preserve_topology=True)
                rec["lines"].append([[round(x, 5), round(y, 5)] for x, y in g.coords])
    roads = [r for r in by_ref.values() if r["lines"]]
    roads.sort(key=lambda r: (r["class"] != "motorway", r["ref"]))
    for r in roads:
        print(r["ref"].ljust(8), r["class"].ljust(9), len(r["lines"]), "pieces", sum(len(x) for x in r["lines"]), "points", r["name"])
    json.dump({"_note": "Motorways and trunk roads with a route number: (c) OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright. Fetched via Overpass 2026-11-29, clipped to the area and simplified to about 30 m.", "roads": roads},
              open(OUT, "w"), separators=(",", ":"))
    print("highways.json", os.path.getsize(OUT), "bytes")


if __name__ == "__main__":
    main()
