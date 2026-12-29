"""python3 left-out.py GAME FOUND.tsv [--accept REASON]: a list of pipelines leaves out nothing that nobody has looked at.

FOUND.tsv is what a list builder writes beside its list: how often, a tab, the kind of thing left out. Every kind has to
be in checks/left-out/GAME.tsv, at least as often, with the reason why it may be left out. So the check fails when a kind
is new or has grown. Fewer than before is fine, and is said.

--accept writes what is new or has grown into that file, with REASON for the new kinds. Look at each one before.
"""

import pathlib
import sys

ACCEPTED = pathlib.Path(__file__).resolve().parent / "left-out"


def rows(path: pathlib.Path, columns: int) -> dict[str, list[str]]:
    """The lines of a file by kind."""
    found: dict[str, list[str]] = {}
    for n, line in enumerate(path.read_text().splitlines(), 1):
        if line.startswith("#"):
            continue
        cells = line.split("\t")
        if len(cells) != columns or not cells[0].isdigit() or not all(cells) or cells[1] in found:
            raise SystemExit(f"FAILED: {path.name}, line {n}: not {columns} filled columns with a kind of its own: {line}")
        found[cells[1]] = cells
    return found


def main() -> None:
    game, source = sys.argv[1], pathlib.Path(sys.argv[2])
    file = ACCEPTED / f"{game}.tsv"
    found = rows(source, 2)
    known = rows(file, 3) if file.exists() else {}
    if not found:
        raise SystemExit(f"FAILED: {source} names nothing at all, so the builder does not count")
    worse = {k: int(n) for k, (n, _) in found.items() if k not in known or int(n) > int(known[k][0])}
    if sys.argv[3:4] == ["--accept"]:
        reason = sys.argv[4]
        for kind, n in worse.items():
            known[kind] = [str(n), kind, known[kind][2] if kind in known else reason]
        head = "# At most so often, what the list leaves out, why it may. Read by checks/left-out.py.\n"
        file.parent.mkdir(exist_ok=True)
        file.write_text(head + "".join("\t".join(known[k]) + "\n" for k in sorted(known)))
        print(f"{game}: {len(worse)} written to {file}")
        return
    for kind, n in sorted(worse.items()):
        before = f"{known[kind][0]} accepted" if kind in known else "new"
        print(f"  {n} ({before}): {kind}")
    if worse:
        raise SystemExit(f"FAILED: {game}: {len(worse)} kinds are left out that nobody has accepted")
    gone = [k for k in known if k not in found]
    print(f"{game}: {len(found)} kinds left out, each accepted with a reason; {len(gone)} accepted ones are gone")


if __name__ == "__main__":
    main()
