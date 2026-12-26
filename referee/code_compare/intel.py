"""Intel's rules that the referee applies itself. The reasons are in RULINGS.md.

Unicorn stands in for Intel's manual. Where it is known to be wrong, or where the
manual leaves a result open, these rules decide. A converter has no say in them.
"""

CF, PF, AF, ZF, SF, DF, OF = 1, 4, 0x10, 0x40, 0x80, 0x400, 0x800
FLAGS = {"CF": CF, "PF": PF, "AF": AF, "ZF": ZF, "SF": SF, "DF": DF, "OF": OF}
STATUS = CF | PF | AF | ZF | SF | OF

EVERY = {"add", "sub", "adc", "sbb", "cmp", "neg", "xadd", "cmpxchg", "popcnt", "popfq", "comiss", "ucomiss", "comisd", "ucomisd", "ptest", "cmpsb", "cmpsw", "cmpsd", "cmpsq", "scasb", "scasw", "scasd", "scasq"}
LOGIC = {"and", "or", "xor", "test"}
SHIFTS = {"shl", "sal", "shr", "sar"}
ROTATES = {"rol", "ror", "rcl", "rcr"}
DOUBLE = {"shld", "shrd"}
FIXED = {
    "inc": (STATUS & ~CF, 0),
    "dec": (STATUS & ~CF, 0),
    "mul": (CF | OF, SF | ZF | AF | PF),
    "imul": (CF | OF, SF | ZF | AF | PF),
    "div": (0, STATUS),
    "idiv": (0, STATUS),
    "bsf": (ZF, STATUS & ~ZF),
    "bsr": (ZF, STATUS & ~ZF),
    "tzcnt": (CF | ZF, OF | SF | PF | AF),
    "lzcnt": (CF | ZF, OF | SF | PF | AF),
    "sahf": (STATUS & ~OF, 0),
    "stc": (CF, 0),
    "clc": (CF, 0),
    "cmc": (CF, 0),
}


def plain(mnemonic: str) -> str:
    """The instruction's name without prefixes, so that "lock add" follows the rules of "add"."""
    return mnemonic.rsplit(" ", 1)[-1]


def counted(mnemonic: str) -> bool:
    return plain(mnemonic) in SHIFTS | ROTATES | DOUBLE


def flag_effect(mnemonic: str, size: int, count: int = 1) -> tuple[int, int] | None:
    """(flags with a defined new value, flags the manual leaves undefined). None: not in this table.

    size is the destination in bytes, count the shift count before masking.
    """
    m = plain(mnemonic)
    if m == "cmpsd" and mnemonic == "cmpsd xmm":
        return 0, 0
    if m in EVERY:
        return STATUS, 0
    if m in LOGIC:
        return STATUS & ~AF, AF
    if m in FIXED:
        return FIXED[m]
    if m in ("bt", "bts", "btr", "btc"):
        return CF, OF | SF | AF | PF
    if not counted(m):
        return None
    n = count & (63 if size == 8 else 31)
    if n == 0:
        return 0, 0
    overflow = (OF, 0) if n == 1 else (0, OF)
    if m in ROTATES:
        return CF | overflow[0], overflow[1]
    if m in DOUBLE and n > size * 8:
        return 0, STATUS
    if m in SHIFTS and m != "sar" and n >= size * 8:
        return SF | ZF | PF | overflow[0], CF | AF | overflow[1]
    return CF | SF | ZF | PF | overflow[0], AF | overflow[1]


def is_nan(v: int, bits: int) -> bool:
    return v & 0x7FFFFFFF > 0x7F800000 if bits == 32 else v & (2**63 - 1) > 0x7FF << 52


def quiet(v: int, bits: int) -> int:
    return v | (1 << 22 if bits == 32 else 1 << 51)


ARITHMETIC = {f"{op}{kind}" for op in ("add", "sub", "mul", "div") for kind in ("ss", "sd", "ps", "pd")}
ARITHMETIC |= {"addsubps", "addsubpd"}
ACROSS = {"haddps", "haddpd", "hsubps", "hsubpd", "dpps", "dppd"}


def lanes(mnemonic: str) -> tuple[int, int]:
    """(bits in one number, how many numbers) of a floating-point instruction on 16 bytes."""
    bits = 64 if mnemonic[-1] == "d" else 32
    return bits, 1 if mnemonic[-2] == "s" else 128 // bits


def two_nans(mnemonic: str, first: int, second: int) -> dict[int, int]:
    """Lanes where both operands are NaN, with Intel's answer: the first operand, made quiet.

    Intel SDM volume 1, table 4-7, row "SNaN and QNaN", "two SNaNs" and "two QNaNs" for SSE and AVX.
    """
    bits, count = lanes(mnemonic)
    mask, out = (1 << bits) - 1, {}
    for i in range(count):
        a, b = first >> i * bits & mask, second >> i * bits & mask
        if is_nan(a, bits) and is_nan(b, bits):
            out[i] = quiet(a, bits)
    return out


def across_unsettled(mnemonic: str, first: int, second: int) -> bool:
    """True when a horizontal instruction may add two NaNs. The order of its operands is not settled."""
    bits = lanes(mnemonic)[0]
    inf = 0x7F800000 if bits == 32 else 0x7FF << 52
    odd = 0
    for v in (first, second):
        for i in range(128 // bits):
            odd += v >> i * bits & inf == inf  # an infinity can make a new NaN on the way
    return odd > 1


def put(value: int, lane: int, bits: int, new: int) -> int:
    mask = (1 << bits) - 1
    return value & ~(mask << lane * bits) | (new & mask) << lane * bits
