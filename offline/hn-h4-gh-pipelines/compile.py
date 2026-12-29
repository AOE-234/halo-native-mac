"""convert/compile.py, with a second try for a file whose function is too long for `converted.h`. Takes the same arguments.

`LOOK_AT` in that header leaves a loop's fast path with `cbnz`, which reaches 1 MiB, and clang does not lengthen a branch
inside inline assembly. A file that fails with "fixup value out of range" is compiled again with a copy of the header that
jumps with `b` instead (128 MiB). Only that file: the copy costs one taken branch on the fast path. It has not been moved into
convert/include/converted.h, where it would belong.
"""
import pathlib
import subprocess
import sys
import tempfile
from unittest import mock

HERE = pathlib.Path(__file__).resolve().parents[2] / "convert"
sys.path.insert(0, str(HERE))

import compile as converter

SHORT = r"ldr w16, [%0]\n cbnz w16, %l1"
LONG = r"ldr w16, [%0]\n cbz w16, 9997f\n b %l1\n9997:"


def main() -> int:
    header = (HERE / "include/converted.h").read_text()
    if header.count(SHORT) != 1:
        raise SystemExit("converted.h has changed: look at this file again")
    run = subprocess.run
    with tempfile.TemporaryDirectory() as folder:
        pathlib.Path(folder, "converted.h").write_text(header.replace(SHORT, LONG))

        def again(command, *args, **kwargs):
            done = run(command, *args, **kwargs)
            if command[0] == "clang" and done.returncode and "fixup value out of range" in done.stderr:
                print(f"long branches: {command[-3]}", flush=True)
                done = run([*command, "-iquote", folder], *args, **kwargs)
            return done

        with mock.patch.object(converter.subprocess, "run", again):
            return converter.main()


if __name__ == "__main__":
    sys.exit(main())
