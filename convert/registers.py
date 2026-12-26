"""Intel registers become C variables and arguments, status flags become C variables, vector registers become Arm vectors.

Step 0's registers.py (this project, tools/step0-code), made fit for a whole engine. A function f_x that works on the register
block becomes g_x, which takes the general registers and xmm0 to xmm3 as arguments and hands back rax. The plain f_x stays as
the way in from outside. Which other registers have to go through the block comes from liveness.py.

A function keeps the plain form when its C hands the whole register block to a helper that is not listed here, or when it does
not keep Windows' calling rules (facts.py).
"""
import re
from typing import Any

import eh
import liveness
from liveness import CALL, SCRATCH, STOPS

ASSIGN = r"\s*(?:=(?!=)|\+=|-=|\*=|/=|%=|&=|\|=|\^=|<<=|>>=|\+\+|--)"
REGISTER = re.compile(r"c->xmm\[(\d|1[0-5])\]")
FLAGS = "CF|PF|AF|ZF|SF|OF"
LIST = rf"\(?((?:Y0_(?:{FLAGS})\|?)+)\)?"
FLOAT_COMPARE = re.compile(r"if\(y0_fcmp(32|64)\(_a,_b,3\)\)\{fl_ZF=1;fl_PF=1;fl_CF=1;\}\s*else if\(y0_fcmp\1\(_a,_b,1\)\)\{fl_CF=1;\}"
                           r"\s*else if\(y0_fcmp\1\(_a,_b,0\)\)\{fl_ZF=1;\}\}")
GPR = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
KEPT = ("rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15")
PARAMETERS = ",".join(f"uint64_t _g_{g}" for g in GPR) + "," + ",".join(f"uint32x4_t p_v{n}" for n in range(4))
# Helpers that touch only the x87 part of the block, the time or the rounding mode.
SMALL = re.compile(r"\b(Y0_RETCHECK|y0_rdtsc|y0_set_mxcsr|y0_st|y0_fpush|y0_fpop|Y0_FTOP|Y0_FCW|Y0_FCW_|Y0_FTW|Y0_FTW_)\(c[,)]")
LABEL = re.compile(r"(L_\w+):;")
BACK = re.compile(r"\bgoto (L_\w+);")


def _set(value: int) -> Any:
    def go(m: re.Match[str]) -> str:
        return "{" + "".join(f"fl_{n}={value};" for n in re.findall(rf"Y0_({FLAGS})", m[1])) + "}"
    return go


def _less(line: str) -> str:
    """Signed 'less than' is SF != OF. After a plain compare or subtract, say so directly."""
    if "_y0f_c=0;" in line and "_y0f_w=(__uint128_t)_y0f_a-_y0f_b" in line:
        line = re.sub(r"if\(\(_y0f_w>>\d+\)&1\)\{fl_CF=1;\}", "fl_CF=_y0f_a<_y0f_b;", line)
        line = line.replace("if(!_y0f_r){fl_ZF=1;}", "fl_ZF=_y0f_a==_y0f_b;")
    sub = re.search(r"if\(\(\(_y0f_a\^_y0f_b\)&\(_y0f_a\^_y0f_r\)\)>>(\d+)&1\)\{fl_OF=1;\}", line)
    if sub and "_y0f_c=0;" in line:
        t = f"int{int(sub[1]) + 1}_t"
        return line.replace(sub[0], sub[0] + f"fl_LT=({t})_y0f_a<({t})_y0f_b;")
    return line + "fl_LT=fl_SF!=fl_OF;" if re.search(r"fl_(SF|OF)=", line) else line


def flags_to_locals(body: str) -> str:
    if "_g_rflags" not in body and "_g_fundef" not in body:
        return body
    t = body.replace("c->rflags=_g_rflags;", "").replace("c->fundef=_g_fundef;", "")
    t = re.sub(r"uint32_t _fu=_g_fundef&Y0_CF;|(?:uint32_t )?_g_fundef[&|]?=[^;]*;", "", t)
    t = t.replace("uint64_t _g_rflags=c->rflags;", "@DECL@").replace("_g_rflags=c->rflags;", "")
    t = re.sub(r"_g_rflags=\(_g_rflags&~\(Y0_CF\|Y0_OF\)\)\|\(_cf\?Y0_CF:0\)\|\(\((.*?)\)\?Y0_OF:0\);", r"fl_CF=!!_cf;fl_OF=!!(\1);", t)
    t = re.sub(rf"_g_rflags=\(_g_rflags&~Y0_({FLAGS})\)\|\((.*?)\?Y0_\1:0\);", r"fl_\1=!!(\2);", t)
    t = t.replace("_g_rflags=(_g_rflags&~Y0_CF)|_cf;", "fl_CF=!!_cf;")
    t = re.sub(rf"_g_rflags(?:&=~{LIST}|=\(_g_rflags&~{LIST}\));", lambda m: _set(0)(re.match(LIST, m[1] or m[2])), t)
    t = re.sub(rf"_g_rflags\|={LIST};", _set(1), t)
    t = t.replace("uint64_t F=_g_rflags;", "")
    t = t.replace("(!!(F&Y0_SF)!=!!(F&Y0_OF))", "fl_LT").replace("(!!(F&Y0_SF)==!!(F&Y0_OF))", "(!fl_LT)")
    t = re.sub(rf"\b(?:F|_g_rflags)&Y0_({FLAGS})\b", r"fl_\1", t)
    left = re.sub(r"_g_rflags(&Y0_DF|\|=Y0_DF;|&=~Y0_DF;)", "", t)
    if "_g_rflags" in left or re.search(r"\bF\b", left) or "_g_fundef" in left:
        return body
    if re.search(r"_g_rflags(\||&=~)", t):  # the direction flag does outlive the function
        t = re.sub(r"return (?=g_|c->rax|_g_rax|_df\()", "c->rflags=_g_rflags;return ", t)
    t = "\n".join(map(_less, t.split("\n")))
    t = FLOAT_COMPARE.sub(lambda m: f"fl_PF=y0_fcmp{m[1]}(_a,_b,3);fl_CF=!y0_fcmp{m[1]}(_a,_b,13);fl_ZF=!y0_fcmp{m[1]}(_a,_b,12);" + "}", t)
    return t.replace("@DECL@", "uint64_t _g_rflags=c->rflags;uint8_t fl_CF=0,fl_PF=0,fl_AF=0,fl_ZF=0,fl_SF=0,fl_OF=0,fl_LT=0;", 1)


def vectors_to_neon(body: str) -> str:
    """Holds each vector register as one Arm vector, so single floats are not moved through integer registers."""
    if re.search(r"_x_\d+(?:\.(?![dq]\[\d\])|\.\w\[\d\](?:[-+*/&|^]|<<|>>)=)|&_x_", body):
        return body
    t = re.sub(r"y0_xmm _x_(\d+)=c->xmm\[\1\];", r"uint32x4_t _v_\1=y0_vd(c->xmm[\1]);", body)
    t = re.sub(r"y0_xmm _x_(\d)=y0_xd\(p_v\1\);", r"uint32x4_t _v_\1=p_v\1;", t)
    t = re.sub(r"\b_x_(\d+)\.q\[0\]=0;_x_\1\.q\[1\]=0;", r"_v_\1=vdupq_n_u32(0);", t)
    t = re.sub(r"\b_x_(\d+)\.d\[(\d)\]=(?!=)([^;]*);", r"_v_\1=vsetq_lane_u32((uint32_t)(\3),_v_\1,\2);", t)
    t = re.sub(r"\b_x_(\d+)\.q\[(\d)\]=(?!=)([^;]*);", r"_v_\1=vreinterpretq_u32_u64(vsetq_lane_u64((uint64_t)(\3),vreinterpretq_u64_u32(_v_\1),\2));", t)
    t = re.sub(r"\b_x_(\d+)=(?!=)([^;]*);", r"_v_\1=y0_vd(\2);", t)
    t = re.sub(r"\b_x_(\d+)\.d\[(\d)\]", r"vgetq_lane_u32(_v_\1,\2)", t)
    t = re.sub(r"\b_x_(\d+)\.q\[(\d)\]", r"vgetq_lane_u64(vreinterpretq_u64_u32(_v_\1),\2)", t)
    return re.sub(r"\b_x_(\d+)\b", r"y0_xd(_v_\1)", t)


def can_be_direct(lines: list[str]) -> bool:
    text = "\n".join(lines[1:-1])
    if "&c->xmm" in text or "c->xmm)" in text:
        return False
    rest = re.sub(r"c->(?:(?:" + "|".join(GPR) + r"|rflags|fundef)\b|xmm\[\d+\])", "", SMALL.sub("", CALL.sub("", text)))
    return not re.search(r"(?<![\w>.])c(?![\w])(?!->)", rest)


def changed_vectors(lines: list[str]) -> int:
    return sum({1 << 6 + int(n) for n in re.findall(rf"c->xmm\[(\d+)\](?:\.\w+\[[^\]]*\])?{ASSIGN}", "\n".join(lines))})


def loops(lines: list[str], waits: set[int]) -> tuple[list[str], bool]:
    """Marks the places where the function looks whether another thread wants the turn."""
    at = {m[1]: k for k, x in enumerate(lines) if (m := LABEL.fullmatch(x))}
    rests = {f"L_{a:x}" for a in waits}
    out, heads = list(lines), set()
    for k, x in enumerate(lines):
        back = [t for t in BACK.findall(x) if at.get(t, 1 << 30) <= k]
        heads.update(back)
        for t in rests.intersection(back):
            out[k] = out[k].replace(f"goto {t};", f"{{WAIT_AGAIN;goto {t};}}")
    for t in heads:
        out[at[t]] = f"{t}:;LOOP_HEAD;"
    return out, bool(heads)


def plain(name: str, lines: list[str], waits: set[int]) -> str:
    """The function on the register block, for the few that need it whole."""
    lines, has_loop = loops(lines, waits)
    has_call = any(m[1] not in STOPS for m in CALL.finditer("\n".join(lines[1:-1])))
    head = "FUNCTION_HEAD;" if has_loop or has_call else ""
    return "\n".join([lines[0] + head, *lines[1:]]) + "\n"


def direct(name: str, lines: list[str], waits: set[int], plan: Any, engine: liveness.Engine, handler: tuple[eh.Function, int, int] | None = None) -> str:
    """handler: for a function that eh.py wraps, what it is, its offset and the base of the image."""
    lines, has_loop = loops(lines, waits)
    shapes = engine.shapes
    leave = liveness.seen(engine.leave["f_" + name])
    t = re.sub(r"c->(" + "|".join(GPR) + r"|rflags|fundef)\b", r"_g_\1", "\n".join(lines[1:-1]))
    t = REGISTER.sub(r"_x_\1", t)
    lives = engine.after_calls("f_" + name)
    after = iter(lives)
    calls = [m for m in CALL.finditer(t) if m[1] not in STOPS]
    if len(calls) != len(lives):
        raise AssertionError(f"{name}: {len(calls)} calls in the text, {len(lives)} in its shape")
    vectors = {int(n) for n in re.findall(r"\b_x_(\d+)\b", t)}
    # xmm0 to xmm3 come back through the block, so one that is read after a call needs a variable even if nothing here names it.
    vectors |= {n for n in range(4) for live, m in zip(lives, calls) if live >> 6 + n & 1 and not m[2]}
    changed = [g for g in GPR if re.search(rf"(?:\b_g_{g}{ASSIGN}|(?:\+\+|--)_g_{g}\b)", t)]
    changed_v = {n for n in vectors if shapes["f_" + name].changed >> 6 + n & 1 or n < 4 and calls}
    everything = "".join(f"c->{g}=_g_{g};" for g in GPR)
    tails: list[str] = []
    close = "EH_CLOSE;" if handler else ""
    arguments = "c," + ",".join(f"_g_{g}" for g in GPR) + "," + ",".join(f"y0_vd(_x_{n})" if n in vectors else f"p_v{n}" for n in range(4))

    def has(live: int, n: int) -> bool:
        return bool(live >> 6 + n & 1)

    def keep(live: int) -> str:
        """Leaves the function with these registers in the block."""
        return "".join(f"c->xmm[{n}]=_x_{n};" for n in sorted(changed_v) if has(live, n)) \
            + "".join(f"c->{g}=_g_{g};" for k, g in enumerate(SCRATCH) if g in changed and live >> k & 1)

    def jump(text: str) -> str:
        """Leaves the function for another one. Out of a try block that takes a second step (eh.py)."""
        if not handler:
            return "{" + text + "}"
        tails.append(text)
        return f"{{goto T_{len(tails) - 1};}}"

    def call(m: re.Match[str]) -> str:
        target = m[1]
        live = 0 if target in STOPS else next(after)
        text = m[0].removesuffix("return;")
        fast = target in shapes and shapes[target].direct
        wants = engine.stores(target, live)
        late = [g for k, g in enumerate(SCRATCH) if live >> k & 1]
        if fast:
            before = "".join(f"c->xmm[{n}]=_x_{n};" for n in sorted(vectors)
                             if has(wants, n) and (n < 6 or n in changed_v))
            before += "".join(f"c->{g}=_g_{g};" for k, g in enumerate(SCRATCH) if wants >> k & 1)
            if m[2]:
                return jump(before + f"return g_{target[2:]}({arguments});")
        else:
            before = everything + "".join(f"c->xmm[{n}]=" + (f"_x_{n};" if n in vectors else f"y0_xd(p_v{n});") for n in range(4)) \
                + "".join(f"c->xmm[{n}]=_x_{n};" for n in sorted(changed_v) if n > 3)
            if target == "y0_dispatch" and engine.direct_slot is not None:
                slot, img_base, c_name = engine.direct_slot
                expr = text.removeprefix("y0_dispatch(c,").removesuffix(");")
                if m[2]:
                    fast_keep = (
                        "".join(f"c->xmm[{n}]=_x_{n};" for n in sorted(changed_v) if n >= 6 and has(leave, n))
                        + "".join(f"c->xmm[{n}]=" + (f"_x_{n};" if n in vectors else f"y0_xd(p_v{n});") for n in range(4) if has(leave, n))
                        + "".join(f"c->xmm[{n}]=_x_{n};" for n in (4, 5) if n in vectors and has(leave, n))
                        + "".join(f"c->{g}=_g_{g};" for k, g in enumerate(SCRATCH) if leave >> k & 1)
                    )

                    def inline_tail(var: str) -> str:
                        return (
                            f"const hn_slot_table *_st=&hn_slot_tables[{slot}];"
                            f"uint64_t _off={var}-(0x{img_base:x}ULL+_st->first);"
                            f"uint32_t _idx=_off<_st->len?_st->dense[_off]:0;"
                            f"y0_converted *_df=_idx?y0_direct_{c_name}[_idx-1]:(y0_converted*)0;"
                            f"if(__builtin_expect(_df!=(y0_converted*)0,1)){{{fast_keep}return _df({arguments});}}"
                            f"{before}y0_dispatch(c,{var});return c->rax;"
                        )

                    if handler:
                        return f"{{t_={expr};" + jump(inline_tail("t_")).removeprefix("{")
                    return jump(f"uint64_t _it={expr};" + inline_tail("_it"))
                back = "".join(f"_x_{n}=c->xmm[{n}];" for n in sorted(vectors) if n < 6 and has(live, n))
                fast_before = "".join(f"c->{g}=_g_{g};" for g in late) + "".join(f"c->xmm[{n}]=_x_{n};" for n in sorted(vectors) if n < 6 and has(live, n))
                return (
                    f"{{uint64_t _it={expr};"
                    f"const hn_slot_table *_st=&hn_slot_tables[{slot}];"
                    f"uint64_t _off=_it-(0x{img_base:x}ULL+_st->first);"
                    f"uint32_t _idx=_off<_st->len?_st->dense[_off]:0;"
                    f"y0_converted *_df=_idx?y0_direct_{c_name}[_idx-1]:(y0_converted*)0;"
                    f"if(__builtin_expect(_df!=(y0_converted*)0,1)){{{fast_before}_g_rax=_df({arguments});_g_rsp+=8;}}"
                    f"else{{{before}y0_dispatch(c,_it);_g_rax=c->rax;_g_rsp=c->rsp;}}"
                    + "".join(f"_g_{g}=c->{g};" for g in late) + back + "}"
                )
            if m[2]:
                if target in STOPS:
                    return "{" + before + text + "return c->rax;}"
                if handler and target == "y0_dispatch":
                    to = text.removeprefix("y0_dispatch(c,").removesuffix(");")
                    return f"{{t_={to};" + jump(before + "y0_dispatch(c,t_);return c->rax;").removeprefix("{")
                return jump(before + text + "return c->rax;")
        back = "".join(f"_x_{n}=c->xmm[{n}];" for n in sorted(vectors) if n < 6 and has(live, n))
        if fast:
            return "{" + before + f"_g_rax=g_{target[2:]}({arguments});_g_rsp+=8;" + "".join(f"_g_{g}=c->{g};" for g in late) + back + "}"
        if target.startswith("f_") or target in ("y0_cpuid", "y0_xsave"):
            late = [g for g in GPR if g not in ("rax", "rsp")]
            back = "".join(f"_x_{n}=c->xmm[{n}];" for n in sorted(vectors))
        return "{" + before + text + "_g_rax=c->rax;_g_rsp=c->rsp;" + "".join(f"_g_{g}=c->{g};" for g in late) + back + "}"

    done = "{" + keep(leave) + close + "return _g_rax;}"
    # Calls first: what they put in contains returns of its own.
    pieces, last = [], 0
    for m in CALL.finditer(t):
        pieces += [re.sub(r"\breturn;", done, t[last:m.start()]), call(m)]
        last = m.end()
    t = "".join(pieces) + re.sub(r"\breturn;", done, t[last:])
    t = t.replace("Y0_RETCHECK(c,", "CHECK_RETURN(c,")
    if "y0_set_mxcsr(c);" in t:  # no calculation may move over a change of the rounding mode
        pins = "".join(f'__asm__ volatile("":"+m"(_x_{n}));' for n in sorted(vectors))
        t = t.replace("y0_set_mxcsr(c);", f"{pins}y0_set_mxcsr(c);{pins}")
    first = "uint64_t _g_rflags=c->rflags;uint32_t _g_fundef=c->fundef;" if "_g_rflags" in t or "_g_fundef" in t else ""
    first += "".join(f"y0_xmm _x_{n}=" + (f"y0_xd(p_v{n});" if n < 4 else f"c->xmm[{n}];") for n in sorted(vectors))
    if plan:
        first += f"FRAME({plan.below});"
    whole = f"FUNCTION_HEAD;\n{t}\n{done}" if has_loop or calls else f"{t}\n{done}"
    if handler:
        whole = eh.wrapped(whole, tails, *handler, sorted(vectors), GPR)
    body = vectors_to_neon(flags_to_locals(first + whole))
    body = body.replace('"+m"(y0_xd(_v_', '"+w"((_v_')
    kept = "".join(f"uint64_t s_{g}=c->{g};" for g in KEPT)
    again = "".join(f"c->{g}=s_{g};" for g in KEPT)
    return (f"NONE uint64_t g_{name}(y0_ctx* restrict c,{PARAMETERS})" + "{\n" + body + "\n}\n"
            f"void f_{name}(y0_ctx* c)" + "{" + kept + f"uint64_t a=c->rsp;c->rax=g_{name}(c," + ",".join(f"c->{g}" for g in GPR)
            + "," + ",".join(f"y0_vd(c->xmm[{n}])" for n in range(4)) + ");c->rsp=a+8;" + again + "}\n")
