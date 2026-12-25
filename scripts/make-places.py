#!/usr/bin/env python3
"""Pack the towns of GeoNames and the outlines of Natural Earth into the two
files that the brick `place` carries. Needs `pip install shapely`.

    scripts/make-places.py FOLDER    write bricks/place/data/

FOLDER holds, from download.geonames.org/export/dump: cities500.txt,
admin1CodesASCII.txt, countryInfo.txt; and from Natural Earth, as GeoJSON:
ne_50m_land, ne_50m_lakes, ne_50m_admin_0_boundary_lines_land,
ne_50m_admin_0_boundary_lines_disputed_areas,
ne_50m_admin_1_states_provinces_lines.
"""
import json
import math
import struct
import sys
import unicodedata
import zlib
from pathlib import Path

from shapely.geometry import LineString, Point, box, mapping, shape

FROM = Path(sys.argv[1])
TO = Path(__file__).parent.parent / "bricks/place/data"
# Parts of a town, and those that are gone.
NOT = {"PPLX", "PPLH", "PPLQ", "PPLW", "PPLCH"}
SEATS = {"PPLA", "PPLA2", "PPLC"}
# Where a macron or a dot below belongs to the language. Elsewhere it is the
# mark of a scholar: people write Thane, not Thāne.
MARKS = {"LV", "LT", "NZ", "PF", "WS", "TO", "CK", "NU", "FJ", "US", "VN", "NG"}
SCHOLAR = {"\u0304", "\u0323", "\u0331", "\u032e"}


def rows(name):
    for line in (FROM / name).read_text(encoding="utf-8").splitlines():
        if line and not line.startswith("#"):
            yield line.split("\t")


def plain(name, country):
    if country not in MARKS:
        apart = unicodedata.normalize("NFD", name)
        if any(c in SCHOLAR for c in apart):
            # They come together with cedillas and the like.
            name = "".join(c for c in apart if not unicodedata.combining(c))
        name = name.translate({ord(c): None for c in "‘’ʻʼʿʾ`"}) if country not in {"FR", "IT", "CA", "BE"} else name
    return unicodedata.normalize("NFC", name)


def varint(n):
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def zigzag(n):
    return varint(n * 2 if n >= 0 else -n * 2 - 1)


def pack(path, parts):
    whole = b"".join(struct.pack("<I", len(p)) + p for p in parts)
    (TO / path).write_bytes(zlib.compress(whole, 9))
    print(path, len(whole), "->", (TO / path).stat().st_size)


def swallowed(all):
    """Parts of a city that the data calls towns: near its middle, in the same
    region, with far fewer people. Seats of a region or a country stay."""
    squares = {}
    for t in all:
        squares.setdefault((int(t["lat"] // 0.25), int(t["lon"] // 0.25)), []).append(t)
    out = set()
    for big in all:
        km = 0.0045 * math.sqrt(big["people"])
        if km < 1:
            continue
        row, column = int(big["lat"] // 0.25), int(big["lon"] // 0.25)
        narrow = math.cos(math.radians(big["lat"]))
        tall, wide = int(km / 27) + 1, int(km / 27 / max(narrow, 0.1)) + 1
        for r in range(row - tall, row + tall + 1):
            for c in range(column - wide, column + wide + 1):
                for t in squares.get((r, c), ()):
                    y, x = (t["lat"] - big["lat"]) * 111.2, (t["lon"] - big["lon"]) * 111.2 * narrow
                    part = t["people"] * 5 <= big["people"] and t["at"] == big["at"] and t["kind"] not in {"PPLA", "PPLC"}
                    if part and math.hypot(x, y) < km:
                        out.add(t["id"])
    return out


def towns():
    countries = {r[0]: r[4] for r in rows("countryInfo.txt")}
    regions = {tuple(r[0].split(".", 1)): plain(r[1], r[0][:2]) for r in rows("admin1CodesASCII.txt")}
    found = [
        {"id": r[0], "name": r[1], "lat": float(r[4]), "lon": float(r[5]), "kind": r[7], "at": (r[8], r[10]), "people": int(r[14] or 0)}
        for r in rows("cities500.txt")
        if r[7] not in NOT
    ]
    found = [t for t in found if t["people"] >= 1000 or t["kind"] in SEATS]
    parts = swallowed(found)
    all = []
    for t in found:
        if t["id"] not in parts:
            lat, lon = (t["lat"] + 90) * 4, (t["lon"] + 180) % 360 * 4
            cell = min(int(lat), 719) * 1440 + int(lon)
            all.append((cell, lat % 1, lon % 1, t["people"], t["at"], plain(t["name"], t["at"][0])))
    all.sort()
    lands = sorted({t[4][0] for t in all})
    spots = sorted({t[4] for t in all})
    at = {s: i for i, s in enumerate(spots)}
    column = lambda f: b"".join(f(t) for t in all)
    cells, last = bytearray(), 0
    for t in all:
        cells += varint(t[0] - last)
        last = t[0]
    pack("towns.bin", [
        "\n".join(countries[c] for c in lands).encode(),
        "\n".join(f"{lands.index(c)}\t{regions.get((c, r), '')}" for c, r in spots).encode(),
        "\n".join(t[5] for t in all).encode(),
        bytes(cells),
        column(lambda t: bytes([int(t[1] * 256)])),
        column(lambda t: bytes([int(t[2] * 256)])),
        # Ten steps for each doubling.
        column(lambda t: bytes([min(255, round(math.log2(max(t[3], 1)) * 10))])),
        column(lambda t: bytes([at[t[4]] & 255])),
        column(lambda t: bytes([at[t[4]] >> 8])),
    ])
    print(len(all), "towns in", len(spots), "regions")


def features(name):
    return json.loads((FROM / f"{name}.geojson").read_text())["features"]


def borders():
    """Those between countries. India's are the ones on its own official maps:
    Natural Earth says for each line how India sees it."""
    sure = "International boundary (verify)"
    india = box(66, 5, 99, 39)
    out, own = [], []
    for name in ["ne_50m_admin_0_boundary_lines_land", "ne_50m_admin_0_boundary_lines_disputed_areas"]:
        for f in features(name):
            p, claim = f["properties"], name.endswith("areas")
            if f["geometry"] and shape(f["geometry"]).intersects(india):
                p["FEATURECLA"] = p["FCLASS_IN"] or ("Unrecognized" if claim else sure)
                if claim and p["FEATURECLA"] == sure:
                    own.append(shape(f["geometry"]))
            elif claim:
                continue
            if p["FEATURECLA"] != "Unrecognized":
                out.append(f)
    # Near the Siachen Glacier two of the lines don't meet.
    glacier = box(77.2, 35.2, 78.2, 35.9)
    west, east = sorted((g for g in own if g.intersects(glacier)), key=lambda g: g.bounds[0])
    ends = [min((Point(g.coords[i]) for i in (0, -1)), key=Point(77.7, 35.5).distance) for g in (west, east)]
    out.append({"properties": {"FEATURECLA": sure}, "geometry": mapping(LineString(ends))})
    return out


def lines(name, keep=lambda p: True, all=None):
    """In hundredths of a degree, simplified a little."""
    out = []
    for f in all or features(name):
        if not f["geometry"] or not keep(f["properties"]):
            continue
        g = shape(f["geometry"]).simplify(0.015)
        for part in getattr(g, "geoms", [g]):
            if part.is_empty:
                continue
            rings = [part.exterior, *part.interiors] if part.geom_type == "Polygon" else [part]
            for ring in rings:
                points = []
                for x, y, *_ in ring.coords:
                    p = (round(x * 100), round(max(-85, min(85, y)) * 100))
                    if not points or points[-1] != p:
                        points.append(p)
                if len(points) > (3 if part.geom_type == "Polygon" else 1):
                    out.append(points)
    data, n = bytearray(varint(len(out))), 0
    for points in out:
        data += varint(len(points))
        x = y = 0
        for p in points:
            data += zigzag(p[0] - x) + zigzag(p[1] - y)
            x, y = p
        n += len(points)
    print(name, len(out), "lines", n, "points")
    return bytes(data)


def world():
    sure = lambda p: p["FEATURECLA"] == "International boundary (verify)"
    all = borders()
    pack("world.bin", [
        lines("ne_50m_land"),
        lines("ne_50m_lakes", lambda p: p["scalerank"] <= 1),
        lines("borders", sure, all),
        lines("borders that are not agreed on", lambda p: not sure(p), all),
        lines("ne_50m_admin_1_states_provinces_lines"),
    ])


towns()
world()
