#!/usr/bin/env python3
"""Add the Niagara River's real outline to data/cameras/lakes.json (W968): "river_areas".

Source: OpenStreetMap (c) contributors, ODbL, via Overpass. The river is a set of water=river
multipolygon relations tagged waterway:name=Niagara River; their outer and inner rings are
assembled with shapely (Grand Island and the other islands come out as holes), merged, clipped to
the working box and simplified to about 20 m.

Run after tools/build_lakes.py (it rewrites lakes.json):
  python3 tools/build_river_areas.py [--cache DIR]
"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import build_lakes as lakes  # noqa: E402
from shapely.geometry import LineString  # noqa: E402
from shapely.ops import polygonize, unary_union  # noqa: E402

PATH = os.path.join(HERE, "..", "data", "cameras", "lakes.json")
# Found by querying water relations near Grand Island (the ones tagged waterway:name=Niagara River).
RELATIONS = [93863, 103655, 103656, 103657, 103659, 104519, 104727, 111577, 17140915]


def faces(lines):
    return unary_union(list(polygonize(unary_union(lines)))) if lines else None


def relation_area(rel):
    outer, inner = [], []
    for m in rel.get("members", []):
        pts = [(p["lon"], p["lat"]) for p in (m.get("geometry") or []) if p]
        if len(pts) >= 2:
            (inner if m.get("role") == "inner" else outer).append(LineString(pts))
    o, i = faces(outer), faces(inner)
    if o is None:
        return None
    return o.difference(i) if i is not None else o


def main():
    q = "[out:json][timeout:120];relation(id:%s);out geom;" % ",".join(map(str, RELATIONS))
    data = lakes.overpass(q, "osm_river_areas_raw.json")
    parts = []
    for rel in data["elements"]:
        a = relation_area(rel)
        if a is not None and not a.is_empty:
            parts.append(a)
            print("relation", rel["id"], "area", round(a.area, 6), "deg2")
    merged = unary_union(parts).intersection(lakes.WORK).simplify(lakes.SIMPLIFY, preserve_topology=True)
    polys = [merged] if merged.geom_type == "Polygon" else list(merged.geoms)
    out = []
    for p in polys:
        if p.area < 1e-6:  # a speck
            continue
        rings = [[[round(x, 5), round(y, 5)] for x, y in p.exterior.coords]] + [[[round(x, 5), round(y, 5)] for x, y in r.coords] for r in p.interiors if r.length > 0.002]
        out.append({"rings": rings})
    d = json.load(open(PATH))
    d["river_areas"] = out
    d["_note"] += " river_areas is the Niagara River's outline (draw even-odd; islands are extra rings)."
    json.dump(d, open(PATH, "w"), separators=(",", ":"))
    print(len(out), "river polygons,", sum(len(r["rings"][0]) for r in out), "exterior points,", sum(len(r["rings"]) - 1 for r in out), "islands")
    print("lakes.json", os.path.getsize(PATH), "bytes")


if __name__ == "__main__":
    main()
