#!/usr/bin/env python3
"""Turn the line icons in icons.json (SVG paths on a 24 px grid) into the
filled outlines GTK can recolour. Needs `pip install svgelements shapely`.

    scripts/make-icons.py            write app/data/icons/
"""
import json
from pathlib import Path

from shapely import LineString, Polygon, unary_union
from svgelements import Line, Move, Close, Path as Svg

ROOT = Path(__file__).parent.parent
OUT = ROOT / "app/data/icons"
# The name GTK asks for: the design's name for it.
NAMES = {
    "yaad-photos": "image", "yaad-heart": "heart", "yaad-select": "select",
    "yaad-sidebar": "panel", "yaad-size": "sliders", "yaad-close": "x",
    "yaad-back": "left", "yaad-next": "right", "yaad-check": "check",
    "yaad-add": "plus", "yaad-people": "users", "yaad-place": "pin",
    "yaad-thing": "tag", "yaad-text": "text", "yaad-trash": "trash",
    "yaad-smart": "wand", "yaad-info": "info", "yaad-copy": "copy",
    "yaad-time": "calendar", "yaad-camera": "camera", "yaad-stack": "layers",
    "yaad-colour": "sun", "yaad-recent": "clock", "yaad-album": "folder",
    "yaad-library": "grid", "yaad-link": "link",
    "yaad-general": "gear", "yaad-models": "chip", "yaad-lock": "lock",
    "yaad-memories": "images", "yaad-cake": "cake",
    "yaad-online": "wifi", "yaad-web": "globe", "yaad-update": "cdown", "yaad-done": "checkc",
    "yaad-minus": "minus", "yaad-down": "down", "yaad-edit": "pencil",
    "yaad-video": "video", "yaad-play": "play", "yaad-pause": "pause",
    "yaad-sound": "sound", "yaad-mute": "mute", "yaad-live": "live",
    "yaad-eraser": "eraser", "yaad-crop": "crop", "yaad-left-turn": "ccw", "yaad-right-turn": "cw",
    "yaad-flip": "flip", "yaad-arrow": "arrow", "yaad-box": "box", "yaad-cover": "cover", "yaad-share": "share", "yaad-phone": "phone",
    # Names GTK and libadwaita ask for themselves.
    "system-search": "search", "edit-find": "search", "window-close": "x",
    "edit-clear": "x", "object-select": "check", "go-previous": "left",
    "go-next": "right",
}


def main():
    icons = json.loads((ROOT / "scripts/icons.json").read_text())
    NAMES["open-menu"] = "menu"

    OUT.mkdir(parents=True, exist_ok=True)

    def lines(source):
        """The strokes, as lists of points on the design's 24 px grid."""
        strokes = []
        for part in Svg(icons[source]):
            if isinstance(part, Move):
                strokes.append([part.end])
            elif isinstance(part, (Line, Close)):
                if part.end is not None:
                    strokes[-1].append(part.end)
            else:
                strokes[-1] += [part.point(i / 24) for i in range(1, 25)]
        return [[(p.x, p.y) for p in s] for s in strokes if len(s) > 1]

    def write(name, shape):
        shape = shape.simplify(0.015)
        d = ""
        for poly in getattr(shape, "geoms", [shape]):
            for ring in [poly.exterior, *poly.interiors]:
                pts = [f"{x*2/3:.2f} {y*2/3:.2f}" for x, y in ring.coords[:-1]]
                d += "M" + "L".join(pts) + "z"
        (OUT / f"{name}-symbolic.svg").write_text(
            '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16">'
            f'<path fill="#222" fill-rule="evenodd" d="{d}"/></svg>\n'
        )

    for name, source in NAMES.items():
        strokes = lines(source)
        shape = unary_union([LineString(s).buffer(0.9, quad_segs=6) for s in strokes])
        if source in ("play", "pause"):  # the design fills them
            shape = unary_union([shape, *map(Polygon, strokes)])
        write(name, shape)
        if source == "heart":
            write(name + "-full", unary_union([shape, Polygon(strokes[0])]))


main()
