"""Places where a loop of an engine finds that it has nothing to do, and goes round again at once.

waits.py finds the loops that do nothing but wait. The loop of a drawing thread does more: it draws. While a map loads
another thread shows the loading page and this one is told to stay out of it, so it goes round and round, asks the same
memory each time, and keeps the one turn for as long as it lasts. The thread that loads has to wait for it after every read.

No rule finds such a loop: some that look the same from outside count, or hold a lock on the way. So each jump stands here by
hand, with its bytes, and only a jump on whose way nothing was changed belongs here. Where it is taken, the turn is handed
over (WAIT_AGAIN in converted.h). In play it is not taken.
"""
from typing import Any

# File: offset of the conditional jump, and its bytes. The first of three is for "stay out of it", the others for "another
# thread draws all pictures", with and without the first.
JUMPS: dict[str, dict[int, str]] = {
    "halo3.dll": {0xB1A18: "0f853e020000", 0xB1C4C: "750e", 0xB1C55: "7505"},
    "halo3odst.dll": {0xBF09C: "0f855f020000", 0xBF2F1: "750e", 0xBF2FA: "7505"},
}


def places(img: Any) -> frozenset[int]:
    """The offsets for this file. Anything that does not fit ends the build."""
    wanted = JUMPS.get(img.name, {})
    for at, text in wanted.items():
        have = bytes(img.file_bytes(at, len(text) // 2)).hex()
        if have != text:
            raise SystemExit(f"{img.name}: at {at:#x} the file has {have}, not {text}: convert/idle.py is for another one")
    return frozenset(wanted)
