#!/usr/bin/env python3
"""Build the WNY Now place names (W970): data/cameras/towns.json.

Source: OpenStreetMap (c) contributors, ODbL, via Overpass: place=city/town/village nodes in the working
box that sit on the US side (inside one of the bundled county outlines: Canada is left blank). Each
gets a tier from its population so the map shows only the big ones when zoomed out:

  tier 1  50,000 and up (Buffalo, Cheektowaga, ...)         shown from the 50-mile view
  tier 2  15,000 - 49,999                                     shown from 25 miles
  tier 3  5,000 - 14,999                                      shown from 10 miles
  tier 4  smaller places                                      shown at 5 miles

A place with no population tag is tier 4 (villages) unless it is a city or town, which is tier 3.

Run after tools/build_boundaries.py (it reads counties.json):  python3 tools/build_towns.py [--cache DIR]
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_lakes as lakes  # noqa: E402
from shapely.geometry import Point, Polygon  # noqa: E402

DATA = os.path.join(HERE, "..", "data", "cameras")


def tier(pop, place):
    if pop is None:
        return 3 if place in ("city", "town") else 4
    return 1 if pop >= 50_000 else 2 if pop >= 15_000 else 3 if pop >= 5_000 else 4


def main():
    s, w, n, e = lakes.QUERY_BBOX
    q = '[out:json][timeout:90];node["place"~"^(city|town|village)$"]["name"](%s,%s,%s,%s);out tags center;' % (s, w, n, e)
    data = lakes.overpass(q, "osm_places_raw.json")
    counties = json.load(open(os.path.join(DATA, "counties.json")))["counties"]
    polys = [Polygon(r) for c in counties for r in c["rings"] if len(r) >= 4]
    out = []
    for el in data["elements"]:
        t = el.get("tags", {})
        pt = Point(el["lon"], el["lat"])
        if not lakes.WORK.contains(pt) or not any(p.contains(pt) for p in polys):
            continue  # off the map, or on the Canadian side
        try:
            pop = int(str(t.get("population", "")).replace(",", "").split()[0])
        except (ValueError, IndexError):
            pop = None
        out.append({"name": t["name"], "lat": round(el["lat"], 5), "lon": round(el["lon"], 5), "place": t["place"], "pop": pop, "tier": tier(pop, t["place"])})
    out.sort(key=lambda r: (r["tier"], -(r["pop"] or 0), r["name"]))
    counts = {k: sum(1 for r in out if r["tier"] == k) for k in (1, 2, 3, 4)}
    print(len(out), "places; by tier:", counts)
    for r in out[:20]:
        print(" ", r["tier"], r["name"], r["pop"])
    json.dump({"_note": "Place names: (c) OpenStreetMap contributors, ODbL 1.0, https://www.openstreetmap.org/copyright . Fetched via Overpass 2026-11-29; US side only.", "towns": out},
              open(os.path.join(DATA, "towns.json"), "w"), separators=(",", ":"))
    print("towns.json", os.path.getsize(os.path.join(DATA, "towns.json")), "bytes")


if __name__ == "__main__":
    main()
