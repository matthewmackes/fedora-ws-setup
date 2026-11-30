#!/usr/bin/env python3
"""Build the WNY Now terrain shading (W967): data/cameras/hillshade.png.

Elevation comes from the public "Terrarium" tiles of the AWS Open Data terrain set (Mapzen/Tilezen,
derived from public-domain and open sources: SRTM, USGS NED/3DEP, ...). They are read once here and
shaded into a small greyscale+alpha image; the app only ever loads the result.

The image is a square in the scope's own projection (miles east and south of Buffalo, so it lines up
with `cameras::geo::project` exactly), covering +-HALF miles. Flat ground and water are fully
transparent; slopes facing the light are white and the shaded side black, both translucent, so it
can be laid over any land colour.

Needs: python3 with numpy and pillow. Network. Run: python3 tools/build_hillshade.py [--cache DIR]
"""
import io
import math
import os
import sys
import urllib.request

import numpy as np
from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "..", "data", "cameras", "hillshade.png")
UA = "neighbourhood-video terrain build script"
CACHE = sys.argv[sys.argv.index("--cache") + 1] if "--cache" in sys.argv else "/tmp"

LAT0, LON0 = 42.8864, -78.8784
HALF = 60.0  # miles either side of Buffalo (the scope is 50, with margin for the window corners)
SIZE = 768  # output pixels per side
Z = 10  # tile zoom (about 110 m per pixel at this latitude)
MILES_PER_DEG_LAT = math.radians(1) * 3958.8
LIGHT_AZ, LIGHT_ALT = 315.0, 40.0  # light from the north-west, as on printed maps
EXAGGERATION = 4.0  # the Southern Tier's relief is gentle: 4x makes it read without shouting
GAIN = 2.2  # strength of the effect, 0..1 alpha per unit of shading
MAX_ALPHA = 144  # keep it subtle: even the steepest slope stays translucent


def tile(x, y):
    path = os.path.join(CACHE, f"terrarium-{Z}-{x}-{y}.png")
    if not os.path.exists(path):
        url = f"https://s3.amazonaws.com/elevation-tiles-prod/terrarium/{Z}/{x}/{y}.png"
        req = urllib.request.Request(url, headers={"User-Agent": UA})
        with urllib.request.urlopen(req, timeout=60) as r:
            open(path, "wb").write(r.read())
    a = np.asarray(Image.open(path).convert("RGB"), dtype=np.float64)
    return a[..., 0] * 256.0 + a[..., 1] + a[..., 2] / 256.0 - 32768.0  # metres


def main():
    # Output pixel -> (miles east, miles south) -> lat/lon.
    xs = (np.arange(SIZE) + 0.5) / SIZE * 2 * HALF - HALF
    east, south = np.meshgrid(xs, xs)
    lat = LAT0 - south / MILES_PER_DEG_LAT
    lon = LON0 + east / (MILES_PER_DEG_LAT * math.cos(math.radians(LAT0)))
    # lat/lon -> fractional global tile coordinates at zoom Z (Web Mercator).
    n = 2 ** Z
    tx = (lon + 180.0) / 360.0 * n
    ty = (1.0 - np.arcsinh(np.tan(np.radians(lat))) / math.pi) / 2.0 * n
    x0, x1, y0, y1 = int(tx.min()) - 1, int(tx.max()) + 1, int(ty.min()) - 1, int(ty.max()) + 1
    big = np.zeros(((y1 - y0 + 1) * 256, (x1 - x0 + 1) * 256))
    for yy in range(y0, y1 + 1):
        for xx in range(x0, x1 + 1):
            big[(yy - y0) * 256:(yy - y0 + 1) * 256, (xx - x0) * 256:(xx - x0 + 1) * 256] = tile(xx, yy)
    # Bilinear sample at each output pixel.
    px = (tx - x0) * 256.0 - 0.5
    py = (ty - y0) * 256.0 - 0.5
    ix, iy = np.floor(px).astype(int), np.floor(py).astype(int)
    fx, fy = px - ix, py - iy
    e = (big[iy, ix] * (1 - fx) * (1 - fy) + big[iy, ix + 1] * fx * (1 - fy) + big[iy + 1, ix] * (1 - fx) * fy + big[iy + 1, ix + 1] * fx * fy)
    # The source has blocks where land was overwritten with a flat lake-surface value (exactly 174.0 m,
    # Lake Erie's level, over a rectangle of Niagara County, for one). Their edges are cliffs in the data
    # and shade as bright straight lines. Real ground is never exactly level over a 3x3 window, so find
    # those cells, grow the area a little, and leave it unshaded.
    flat = np.ones(e.shape, dtype=bool)
    for dy in (-1, 0, 1):
        for dx in (-1, 0, 1):
            flat &= np.abs(e - np.roll(np.roll(e, dy, 0), dx, 1)) < 0.02
    grown = flat.copy()
    for dy in range(-3, 4):
        for dx in range(-3, 4):
            grown |= np.roll(np.roll(flat, dy, 0), dx, 1)
    # Smooth the elevations a little before shading: the source has pixel-scale speckle that reads as
    # grain at the closest zoom. A Gaussian of about 1.4 px keeps ridges and the escarpment.
    k = np.exp(-0.5 * (np.arange(-4, 5) / 1.4) ** 2)
    k /= k.sum()
    es = e
    for axis in (0, 1):
        es = np.apply_along_axis(lambda v: np.convolve(np.pad(v, 4, mode="edge"), k, mode="valid"), axis, es)
    # Hillshade (Horn's method via numpy gradients). Grid spacing in metres.
    cell = 2 * HALF / SIZE * 1609.344
    dzdy, dzdx = np.gradient(es * EXAGGERATION, cell)  # dzdy: rows run south
    slope = np.arctan(np.hypot(dzdx, dzdy))
    aspect = np.arctan2(dzdy, -dzdx)  # downslope direction, radians from east, counter-clockwise (rows run south)
    zen = math.radians(90.0 - LIGHT_ALT)
    az = math.radians(360.0 - LIGHT_AZ + 90.0)
    hs = np.cos(zen) * np.cos(slope) + np.sin(zen) * np.sin(slope) * np.cos(az - aspect)
    d = (hs - math.cos(zen)) * GAIN  # 0 on flat ground, + toward the light, - away from it
    alpha = np.clip(np.abs(d) * 255.0, 0, MAX_ALPHA)
    grey = np.where(d >= 0, 255, 0)
    # Water is flat, so it is already transparent; also drop tiny noise so flat land compresses to nothing.
    # Fade the shading out toward the masked areas instead of stopping at a straight edge: blur the mask
    # (three box passes are close to a Gaussian) and scale the strength by what is left.
    soft = grown.astype(np.float64)
    for _ in range(3):
        for axis in (0, 1):
            k = np.ones(13) / 13.0
            soft = np.apply_along_axis(lambda v: np.convolve(v, k, mode="same"), axis, soft)
    alpha = alpha * (1.0 - np.clip(soft * 1.6, 0.0, 1.0))
    alpha = np.where(grown, 0, alpha)
    alpha = np.where(alpha < 3, 0, alpha)
    # Quantise to steps of 8: invisible at this strength, but it lets the PNG compress much better.
    alpha = np.round(alpha / 8.0) * 8.0
    img = Image.fromarray(np.dstack([grey, alpha]).astype(np.uint8), mode="LA")
    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    img.save(OUT, optimize=True)
    print("elevation range m:", float(e.min()), float(e.max()))
    print("hillshade.png", os.path.getsize(OUT), "bytes,", SIZE, "x", SIZE, "covering +-", HALF, "miles")


if __name__ == "__main__":
    main()
