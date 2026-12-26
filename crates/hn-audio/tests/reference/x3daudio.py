"""Asks the original X3DAudio code for its answers, for the check in checks/P2.5.zsh.

usage: uv run --offline --with unicorn==2.1.4 python -I x3daudio.py xaudio2_9redist.dll CASES OUT

Runs X3DAudioInitialize and X3DAudioCalculate of the player's own file in the Unicorn emulator (GPL-2.0, a separate test
program that is never part of the app). Nothing of the file is started or kept: OUT has our random questions and its
answers, and stays out of git. Each case is one block of 2048 bytes before the call and one after it; the addresses in it
count from BASE. `examples/x3d_compare.rs` reads it.
"""

import pathlib
import random
import struct
import sys

import unicorn as U
from unicorn import x86_const as R

BASE, STACK, END, SIZE = 0x1000_0000, 0x2000_0000, 0x3000_0000, 2048
INITIALIZE, CALCULATE = 0x58E30, 0x5A4B0
LISTENER, EMITTER, SETTINGS, CONES, ANGLES = 64, 128, 256, (320, 352), 384
CURVES, POINTS, MATRIX, DELAYS = 416, 512, 1024, 1280
GAME = 0x1003D  # the flags Halo 3 uses


def load(path: str) -> tuple[U.Uc, int]:
    data = pathlib.Path(path).read_bytes()
    pe = struct.unpack_from("<I", data, 0x3C)[0]
    count, optional = struct.unpack_from("<H", data, pe + 6)[0], struct.unpack_from("<H", data, pe + 20)[0]
    base, size = struct.unpack_from("<Q", data, pe + 48)[0], struct.unpack_from("<I", data, pe + 80)[0]
    cpu = U.Uc(U.UC_ARCH_X86, U.UC_MODE_64)
    cpu.mem_map(base, (size + 0xFFF) & ~0xFFF)
    for n in range(count):
        virtual, at, raw, file = struct.unpack_from("<IIII", data, pe + 24 + optional + 40 * n + 8)
        cpu.mem_write(base + at, data[file : file + min(raw, virtual)])
    for at in (BASE, STACK, END):
        cpu.mem_map(at, 0x10000)
    return cpu, base


def call(cpu: U.Uc, function: int, ints: list[int], fifth: int = 0, speed: float = 0.0) -> None:
    rsp = STACK + 0x8000 - 8
    cpu.mem_write(rsp, struct.pack("<QQQQQQ", END, 0, 0, 0, 0, fifth))
    cpu.reg_write(R.UC_X86_REG_RSP, rsp)
    cpu.reg_write(R.UC_X86_REG_MXCSR, 0x1F80)
    for register, value in zip((R.UC_X86_REG_RCX, R.UC_X86_REG_RDX, R.UC_X86_REG_R8, R.UC_X86_REG_R9), ints):
        cpu.reg_write(register, value)
    if speed:
        cpu.reg_write(R.UC_X86_REG_XMM1, struct.unpack("<I", struct.pack("<f", speed))[0])
    cpu.emu_start(function, END, count=1_000_000)


def unit(r: random.Random) -> list[float]:
    while True:
        v = [r.uniform(-1, 1) for _ in range(3)]
        size = sum(x * x for x in v) ** 0.5
        if 0.1 < size <= 1:
            return [x / size for x in v]


def frame(r: random.Random) -> list[float]:
    """Two directions at right angles."""
    front, other = unit(r), unit(r)
    along = sum(a * b for a, b in zip(front, other))
    top = [b - along * a for a, b in zip(front, other)]
    size = sum(x * x for x in top) ** 0.5
    return front + [x / size for x in top] if size > 0.1 else frame(r)


def question(r: random.Random, n: int) -> tuple[bytearray, int, float]:
    """The first half asks as the game does; the second half uses everything the interface has."""
    game = n % 2 == 0
    block = bytearray(SIZE)
    mask = 0x3F if game else r.choice([0x3, 0xB, 0x33, 0x3F, 0x63F, 0xFF, 0x60F, 0x107, 0x3B])
    speed = 343.5 if game else r.uniform(1, 2000)
    outputs = mask.bit_count()
    channels = 1 if game or r.random() < 0.5 else r.randint(2, 6)
    flags = GAME if game else r.getrandbits(7) | r.choice([0, 0x10000, 0x20000, 0x30000]) | 1
    if mask != 3:
        flags &= ~2
    if not mask & 8:
        flags &= ~0x20000
    if not mask & 4:
        flags &= ~0x10000

    def cone(which: int) -> int:
        if game or r.random() < 0.5:
            return 0
        inner = r.uniform(0, 6)
        levels = [r.uniform(0, 2), r.uniform(0, 2), r.uniform(0, 1), r.uniform(0, 1), r.uniform(0, 2), r.uniform(0, 2)]
        struct.pack_into("<8f", block, CONES[which], inner, r.uniform(inner, 6.28), *levels)
        return BASE + CONES[which]

    def curve(which: int) -> int:
        if game or r.random() < 0.5:
            return 0
        count = r.randint(2, 8)
        places = [0.0, *sorted(r.uniform(0.01, 0.99) for _ in range(count - 2)), 1.0]
        for k, place in enumerate(places):
            struct.pack_into("<2f", block, POINTS + 64 * which + 8 * k, place, r.uniform(0, 1))
        struct.pack_into("<QI", block, CURVES + 16 * which, BASE + POINTS + 64 * which, count)
        return BASE + CURVES + 16 * which

    far = r.choice([0.5, 5, 50])
    place = [r.uniform(-far, far) for _ in range(3)]
    here = [0.0] * 3 if game else [r.uniform(-far, far) for _ in range(3)]
    moving = [r.uniform(-30, 30) for _ in range(6)]
    struct.pack_into("<12fQ", block, LISTENER, *frame(r), *here, *moving[:3], cone(0))
    radius = 0.0 if game or r.random() < 0.5 else r.uniform(0, 2 * far)
    tilt = 0.0 if radius == 0 or r.random() < 0.5 else r.uniform(0, 0.78)
    ring = r.uniform(0, 3)
    for k in range(channels):
        struct.pack_into("<f", block, ANGLES + 4 * k, r.uniform(0, 6.28))
    curves = [curve(k) for k in range(5)]
    struct.pack_into("<Q12fffIf", block, EMITTER, cone(1), *frame(r), *place, *moving[3:], radius, tilt, channels, ring)
    scale = 3.4028234663852886e38 if game else r.uniform(0.1, 2 * far)
    struct.pack_into("<6Q2f", block, EMITTER + 72, BASE + ANGLES, *curves, scale, 0.0 if game else r.choice([0, 1, 3]))
    struct.pack_into("<QQII", block, SETTINGS, BASE + MATRIX, BASE + DELAYS, channels, outputs)
    struct.pack_into("<IfI", block, SIZE - 16, mask, speed, flags)
    return block, flags, speed


def main() -> None:
    path, count, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    cpu, base = load(path)
    r = random.Random(25)
    with open(out, "wb") as file:
        for n in range(count):
            block, flags, speed = question(r, n)
            cpu.mem_write(BASE, bytes(block))
            mask = struct.unpack_from("<I", block, SIZE - 16)[0]
            call(cpu, base + INITIALIZE, [mask, 0, BASE], speed=speed)
            call(cpu, base + CALCULATE, [BASE, BASE + LISTENER, BASE + EMITTER, flags], BASE + SETTINGS)
            file.write(block + cpu.mem_read(BASE, SIZE))
    print(f"{count} cases")


main()
