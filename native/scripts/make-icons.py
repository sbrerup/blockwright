#!/usr/bin/env python3
"""Makes the application's symbolic icons from Lucide's.

Lucide draws its icons as strokes. GTK 4.14 recolours a symbolic icon by overriding the fill
of its paths, so a stroked icon comes out as a blob. This turns every stroke into the outline
it covers and writes each icon as `lucide-<name>-symbolic.svg` with filled paths only.

It needs picosvg, which is not installed on the machine; run it in a throwaway container, with
the `icons` folder of the `lucide-static` package (same version as `lucide-react` in
package.json) mounted:

    docker run --rm -v /path/to/lucide-static/icons:/in:ro -v "$PWD/native:/native" \
        python:3.12-slim sh -c 'pip install -q picosvg && \
        python -I /native/scripts/make-icons.py /in /native/app/data/icons/scalable/actions'

To add an icon, add its Lucide name to ICONS, run this again and list the new file in
app/data/blockwright.gresource.xml.
"""

import sys
import xml.etree.ElementTree as ET
from pathlib import Path

from picosvg.svg import SVG

ICONS = """
square-dashed box eraser paintbrush slash shapes paint-bucket arrow-up-from-line pipette
flip-horizontal-2 flip-vertical-2 rotate-ccw rotate-cw
blocks clipboard-paste copy copy-plus scissors trash-2 move replace scan square-stack list-checks
eye eye-off layers grid-3x3 ruler crosshair focus maximize house camera image
undo-2 redo-2 download upload folder-open save file-plus
menu panel-right search x plus minus check chevron-down chevron-right
keyboard settings sliders-horizontal info circle-question-mark mouse-pointer-2 hand pencil
zoom-in zoom-out package cuboid
""".split()

SVG_NS = "http://www.w3.org/2000/svg"
INHERITED = ("fill", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin")


def convert(source: str) -> str:
    root = ET.fromstring(source)
    # picosvg reads the stroke settings from a group, not from the root element.
    group = ET.Element(f"{{{SVG_NS}}}g")
    for name in INHERITED:
        value = root.attrib.pop(name, None)
        if value is not None:
            group.set(name, "#000000" if value == "currentColor" else value)
    for child in list(root):
        root.remove(child)
        group.append(child)
    root.append(group)
    root.attrib.pop("class", None)
    ET.register_namespace("", SVG_NS)
    outlined = SVG.fromstring(ET.tostring(root, encoding="unicode")).topicosvg(ndigits=2)
    paths = []
    for element in ET.fromstring(outlined.tostring()).iter(f"{{{SVG_NS}}}path"):
        d = element.get("d")
        if not d:
            continue
        rule = element.get("fill-rule")
        paths.append(f'<path d="{d}" fill="#222222"' + (f' fill-rule="{rule}"' if rule else "") + "/>")
    if not paths:
        raise ValueError("no paths came out")
    view_box = root.get("viewBox", "0 0 24 24")
    return (
        f'<svg xmlns="{SVG_NS}" width="16" height="16" viewBox="{view_box}">'
        + "".join(paths)
        + "</svg>\n"
    )


def main() -> None:
    source_dir, target_dir = Path(sys.argv[1]), Path(sys.argv[2])
    target_dir.mkdir(parents=True, exist_ok=True)
    for name in ICONS:
        text = convert((source_dir / f"{name}.svg").read_text(encoding="utf-8"))
        (target_dir / f"lucide-{name}-symbolic.svg").write_text(text, encoding="utf-8")
        print(f"{name}: {len(text)} bytes")


if __name__ == "__main__":
    main()
