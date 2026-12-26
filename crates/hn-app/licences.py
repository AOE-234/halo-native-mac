"""cargo metadata ... | licences.py FOLDER: the licence texts of every outside crate that hn-app is built from."""

import json
import pathlib
import sys

# For crates that name the MIT licence but come without its text.
MIT = """
--- The MIT licence

Copyright (c) the authors of {name}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation
files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy,
modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the
Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE
WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
"""

data = json.load(sys.stdin)
folder = pathlib.Path(sys.argv[1])
packages = {p["id"]: p for p in data["packages"]}
nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
todo = [i for i, p in packages.items() if p["name"] == "hn-app"]
used: set[str] = set()
while todo:
    this = todo.pop()
    if this in used:
        continue
    used.add(this)
    for dep in nodes[this]["deps"]:
        if any(kind["kind"] is None for kind in dep["dep_kinds"]):
            todo.append(dep["pkg"])
without = []
count = 0
for i in sorted(used):
    package = packages[i]
    if package["source"] is None:
        continue
    home = pathlib.Path(package["manifest_path"]).parent
    texts = sorted(
        f for f in home.iterdir() if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE"))
    )
    if package.get("license_file"):
        supplied = home / package["license_file"]
        if supplied.is_file() and supplied not in texts:
            texts.append(supplied)
    license_str = package.get("license") or ""
    parts = [f"{package['name']} {package['version']}: {license_str}\n{package['repository']}\n"]
    parts += [f"\n--- {f.name}\n\n{f.read_text(errors='replace')}" for f in texts]
    if not texts and "MIT" in license_str:
        parts.append(MIT.format(name=package["name"]))
    elif not texts:
        without.append(package["name"])
    (folder / f"{package['name']}.txt").write_text("".join(parts))
    count += 1
print(f"{count} licences" + (f"; without a text of their own: {', '.join(without)}" if without else ""))
