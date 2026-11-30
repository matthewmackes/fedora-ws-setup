#!/usr/bin/env python3
"""Build the WNY Now boundary data (W967): counties, lake/marine forecast zones and the US/Canada
land split, as small JSON files under data/cameras/.

  counties.json       NWS county zones (US government, public domain) for the counties around Buffalo.
  marine_zones.json   NWS Lake Erie / Lake Ontario forecast zones (public domain).
  border.json         United States and Canada land polygons from Natural Earth (public domain),
                      clipped to the 50-mile area plus a margin.

Needs: python3, shapely (pip install shapely). Network. Run from anywhere:
  python3 tools/build_boundaries.py [--cache DIR]
Outputs are committed, so the app never needs this at run time.
"""
import json
import os
import sys
import urllib.request

from shapely.geometry import box, shape, mapping, Point
from shapely.ops import unary_union

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "data", "cameras")
UA = "neighbourhood-video map data build script"
CACHE = sys.argv[sys.argv.index("--cache") + 1] if "--cache" in sys.argv else "/tmp"

BUFFALO = (-78.8784, 42.8864)
# The 50-mile scope plus a margin, in degrees (1 deg lat = 69 mi, 1 deg lon = 50.5 mi at 42.9 N).
BBOX = box(BUFFALO[0] - 1.25, BUFFALO[1] - 0.85, BUFFALO[0] + 1.25, BUFFALO[1] + 0.85)

COUNTIES = {  # NWS zone id -> name
    "NYC029": "Erie", "NYC063": "Niagara", "NYC037": "Genesee", "NYC073": "Orleans", "NYC121": "Wyoming",
    "NYC009": "Cattaraugus", "NYC013": "Chautauqua", "NYC003": "Allegany", "NYC051": "Livingston", "NYC055": "Monroe",
}


def get(url, accept=None):
    req = urllib.request.Request(url, headers={"User-Agent": UA, **({"Accept": accept} if accept else {})})
    with urllib.request.urlopen(req, timeout=120) as r:
        return r.read()


def rings(geom, tol):
    """Simplified exterior rings of a (Multi)Polygon, as [[lon, lat], ...] lists rounded to 4 places."""
    g = geom.simplify(tol, preserve_topology=True)
    polys = [g] if g.geom_type == "Polygon" else list(g.geoms)
    out = []
    for p in polys:
        if p.is_empty:
            continue
        out.append([[round(x, 4), round(y, 4)] for x, y in p.exterior.coords])
    return out


def nws_zone(kind, zid):
    d = json.loads(get(f"https://api.weather.gov/zones/{kind}/{zid}", "application/geo+json"))
    return d["properties"]["name"], shape(d["geometry"])


def counties():
    out = []
    for zid, name in COUNTIES.items():
        _, g = nws_zone("county", zid)
        g = g.intersection(BBOX)
        if g.is_empty:
            continue
        out.append({"id": zid, "name": name, "rings": rings(g, 0.0008)})
        print("county", zid, name, sum(len(r) for r in out[-1]["rings"]), "points")
    return out


def marine():
    out = []
    for area in ("LE", "LO"):
        lst = json.loads(get(f"https://api.weather.gov/zones?type=coastal&area={area}", "application/geo+json"))
        for f in lst["features"]:
            zid = f["properties"]["id"]
            name, g = nws_zone("coastal", zid)
            g = g.intersection(BBOX)
            if g.is_empty:
                continue
            out.append({"id": zid, "name": name, "rings": rings(g, 0.001)})
            print("marine", zid, name, sum(len(r) for r in out[-1]["rings"]), "points")
    return out


def countries():
    path = os.path.join(CACHE, "ne_10m_admin_0_countries.geojson")
    if not os.path.exists(path):
        url = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/ne_10m_admin_0_countries.geojson"
        print("downloading", url)
        open(path, "wb").write(get(url))
    d = json.load(open(path))
    pick = {}
    for f in d["features"]:
        a3 = f["properties"].get("ADM0_A3") or f["properties"].get("ISO_A3")
        if a3 in ("USA", "CAN"):
            pick[a3] = shape(f["geometry"]).intersection(BBOX)
    return {"us": rings(pick["USA"], 0.001), "canada": rings(pick["CAN"], 0.001), "_us_geom": pick["USA"], "_ca_geom": pick["CAN"]}


def main():
    os.makedirs(OUT, exist_ok=True)
    c = counties()
    json.dump({"_note": "NWS county zones (public domain), clipped to the 50-mile area and simplified. Fetched 2026-11-29.", "counties": c},
              open(os.path.join(OUT, "counties.json"), "w"), separators=(",", ":"))
    m = marine()
    json.dump({"_note": "NWS Lake Erie and Lake Ontario forecast zones (public domain), clipped and simplified. Fetched 2026-11-29.", "zones": m},
              open(os.path.join(OUT, "marine_zones.json"), "w"), separators=(",", ":"))
    b = countries()
    # Sanity: Buffalo is in the US, Fort Erie (Ontario) is in Canada.
    assert b["_us_geom"].contains(Point(BUFFALO)), "Buffalo must be in the US polygon"
    assert b["_ca_geom"].contains(Point(-78.93, 42.90)) or b["_ca_geom"].contains(Point(-78.95, 42.93)), "Fort Erie must be Canadian"
    json.dump({"_note": "United States and Canada polygons from Natural Earth (public domain), clipped to the area and simplified.",
               "us": b["us"], "canada": b["canada"]},
              open(os.path.join(OUT, "border.json"), "w"), separators=(",", ":"))
    for n in ("counties.json", "marine_zones.json", "border.json"):
        print(n, os.path.getsize(os.path.join(OUT, n)), "bytes")


if __name__ == "__main__":
    main()
