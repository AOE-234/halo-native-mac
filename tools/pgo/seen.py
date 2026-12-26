"""seen.py RAW... OUT: joins recordings and keeps only the functions that ran.

clang takes a function that is in the profile with nothing but zeros for cold, and makes it small and slow. One that is not in
the profile is compiled as without one. A recording is a few matches, and an engine has maps and missions that were not among
them, so those functions have to go. It also leaves out what the other engines in the same program have: they did not run.
"""
import pathlib
import subprocess
import sys
import tempfile

MERGE = ["xcrun", "llvm-profdata", "merge"]


def main() -> None:
    *raw, out = sys.argv[1:]
    with tempfile.TemporaryDirectory() as folder:
        text, less = pathlib.Path(folder, "all.txt"), pathlib.Path(folder, "less.txt")
        subprocess.run([*MERGE, "-text", "-o", text, *raw], check=True)
        head, *records = text.read_text().split("\n\n")
        # The first record comes right behind the lines that say what kind of file it is.
        lines = head.split("\n")
        start = next(n for n, line in enumerate(lines) if line and line[0] not in ":#")
        kind, records = lines[:start], ["\n".join(lines[start:]), *records]
        if ":ir" not in kind:
            raise SystemExit("this is not a recording of -fprofile-generate")
        kept = [r for r in records if ran(r)]
        less.write_text("\n".join(kind) + "\n" + "\n\n".join(kept) + "\n\n")
        subprocess.run([*MERGE, "-o", out, less], check=True)
    print(f"{len(kept)} of {len(records)} functions ran, {pathlib.Path(out).stat().st_size} bytes: {out}")


def ran(record: str) -> bool:
    lines = record.strip("\n").split("\n")
    numbers = [line for line in lines if not line.startswith("#")]
    if len(numbers) < 3:
        return False
    count = int(numbers[2])  # name, hash, how many counters, the counters
    return any(int(x) for x in numbers[3:3 + count])


if __name__ == "__main__":
    main()
