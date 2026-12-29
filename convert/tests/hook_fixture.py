"""Writes a hook list for the nine places in docs/plan.md, 3. Written before the referee had its own
(referee/hooks/halo3.toml); checks/P1.1.zsh still uses this one.

  hook_fixture.py DLL OUT.toml

The places come from the plan's table and the expected bytes from the file, so nothing of the game is kept here. Then it
changes one byte of every entry in turn: each of those lists must be refused.
"""
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import hooks
import image

PLAN = pathlib.Path(__file__).resolve().parents[2] / "docs/plan.md"


def entries(img: image.Image) -> list[str]:
    rows = {}
    for line in PLAN.read_text().splitlines():
        if m := re.match(r"\| (Replace one call|Replace a function|Replace an import|Call or read only) \| (.*) \|$", line):
            rows[m[1]] = m[2]
    out = []
    for row, text in rows.items():
        for part in text.split(", "):
            words = re.findall(r"`([^`]+)`", part)
            rva = int(words[-1] if row != "Replace one call" else words[0], 16)
            slot = img.imports.get(img.base + rva)
            verb = "call" if row == "Call or read only" else "replace"
            if row == "Replace one call":
                kind, size, more = "replace_call", 5, f"target = {int(words[1], 16):#x}\n"
            elif slot:
                kind, size, more = f"{verb}_import", 8, f'name = "{slot[1]}"\n'
                if words[0] != slot[1]:
                    raise SystemExit(f"the plan calls {rva:#x} {words[0]}, the file {slot[1]}")
            else:
                kind, size, more = f"{verb}_function", 8, ""
            what = part.split("`")[0].strip() or words[0]
            out.append(f'[[hook]]\nwhat = "{what}"\nkind = "{kind}"\nrva = {rva:#x}\nbytes = "{img.file_bytes(rva, size).hex(" ")}"\n{more}')
    return out


def main(dll: str, out: str) -> None:
    img = image.Image(dll)
    starts = {f["start"] for f in img.functions()[0]}
    head, places, file = f'image = "{img.name}"\nsha256 = "{img.sha256}"\n\n', entries(img), pathlib.Path(out)
    if len(places) != 9:
        raise SystemExit(f"{len(places)} places in the plan, not nine")
    refused = 0
    for n, p in enumerate(places):
        first = re.search(r'bytes = "(..)', p)
        assert first is not None
        wrong = p.replace(first[0], f'bytes = "{int(first[1], 16) ^ 1:02x}')
        file.write_text(head + "\n".join([*places[:n], wrong, *places[n + 1:]]))
        try:
            hooks.read(file, img, starts)
        except hooks.BadHook:
            refused += 1
    file.write_text(head + "\n".join(places))
    print(f"{hooks.read(file, img, starts).count()} places fit the file; {refused} of {len(places)} lists with one wrong byte refused")
    if refused != len(places):
        raise SystemExit(1)


if __name__ == "__main__":
    main(*sys.argv[1:])
