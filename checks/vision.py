"""python3 vision.py PIPELINES.json: Halo 4's list has every shape for Promethean Vision too.

The vision draws what stands out into the depth alone, but leaves the lit scene (format 26) bound with nothing written to
it (halo4.dll 32aea4). Metal wants that format in the pipeline. So each shape that is listed for depth alone, without a
colour target, must be there with format 26 and write mask 0 too, with a pixel shader and without one.
"""

import json
import pathlib
import sys

DEPTH, LIT = 20, 26


def main() -> None:
    alone: set[str] = set()
    vision: set[str] = set()
    # One entry on a line: the whole file at once would take gigabytes.
    with pathlib.Path(sys.argv[1]).open() as lines:
        for line in lines:
            if not line.lstrip(",").startswith('{"kind"') or '"depth_only"' not in line:
                continue
            p = json.loads(line.strip().strip(","))
            if "depth_only" not in p.get("rules", []) or p["dsv_format"] != DEPTH:
                continue
            shape = json.dumps([p["vs"], p["ps"], p["input_layout"], p["topology"]])
            if not p["rtv_formats"]:
                alone.add(shape)
            elif p["rtv_formats"] == [LIT] and p["blend"]["targets"][0]["write_mask"] == 0:
                vision.add(shape)
    pixels = sum(json.loads(shape)[1] is not None for shape in vision)
    print(f"{len(alone)} shapes for depth alone, {len(alone & vision)} of them for Promethean Vision, {pixels} with a pixel shader")
    if not alone or not pixels or alone - vision:
        raise SystemExit("FAILED: shapes are missing, and the vision would end the match")


if __name__ == "__main__":
    main()
