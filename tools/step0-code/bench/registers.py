"""Keeps Intel vector registers and status flags in C local variables.

As shipped, decanter leaves the vector registers in the register block in memory. Every game store
might change that block as far as the compiler knows, so each float operation waited for a store
and a reload. It also packs all flags into one value that it saves at every return, so the compiler
had to work out flags nobody reads. Windows' calling rules do not keep flags across calls.
A function with a flag pattern not listed here keeps decanter's own form.
"""
import re
from typing import Any

REGISTER = re.compile(r"c->xmm\[(\d|1[0-5])\]")
NAMES = "CF|PF|AF|ZF|SF|OF"
LIST = rf"\(?((?:Y0_(?:{NAMES})\|?)+)\)?"
FLOAT_COMPARE = re.compile(r"if\(y0_fcmp(32|64)\(_a,_b,3\)\)\{fl_ZF=1;fl_PF=1;fl_CF=1;\}\s*else if\(y0_fcmp\1\(_a,_b,1\)\)\{fl_CF=1;\}"
                           r"\s*else if\(y0_fcmp\1\(_a,_b,0\)\)\{fl_ZF=1;\}\}")
stats: dict[str, Any] = {"direct": 0, "not_direct": 0, "rewritten": 0, "kept": 0, "union_kept": 0, "first_kept": ""}


def _set(value: int) -> Any:
    def go(m: re.Match[str]) -> str:
        return "{" + "".join(f"fl_{n}={value};" for n in re.findall(rf"Y0_({NAMES})", m[1])) + "}"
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
    t = body.replace("c->rflags=_g_rflags;", "").replace("c->fundef=_g_fundef;", "")
    t = re.sub(r"uint32_t _fu=_g_fundef&Y0_CF;|(?:uint32_t )?_g_fundef[&|]?=[^;]*;", "", t)
    t = t.replace("uint64_t _g_rflags=c->rflags;", "@DECL@").replace("_g_rflags=c->rflags;", "")
    t = re.sub(r"_g_rflags=\(_g_rflags&~\(Y0_CF\|Y0_OF\)\)\|\(_cf\?Y0_CF:0\)\|\(\((.*?)\)\?Y0_OF:0\);", r"fl_CF=!!_cf;fl_OF=!!(\1);", t)
    t = re.sub(rf"_g_rflags=\(_g_rflags&~Y0_({NAMES})\)\|\((.*?)\?Y0_\1:0\);", r"fl_\1=!!(\2);", t)
    t = t.replace("_g_rflags=(_g_rflags&~Y0_CF)|_cf;", "fl_CF=!!_cf;")
    t = re.sub(rf"_g_rflags(?:&=~{LIST}|=\(_g_rflags&~{LIST}\));", lambda m: _set(0)(re.match(LIST, m[1] or m[2])), t)
    t = re.sub(rf"_g_rflags\|={LIST};", _set(1), t)
    t = t.replace("uint64_t F=_g_rflags;", "")
    t = t.replace("(!!(F&Y0_SF)!=!!(F&Y0_OF))", "fl_LT").replace("(!!(F&Y0_SF)==!!(F&Y0_OF))", "(!fl_LT)")
    t = re.sub(rf"\b(?:F|_g_rflags)&Y0_({NAMES})\b", r"fl_\1", t)
    left = re.sub(r"_g_rflags(&Y0_DF|\|=Y0_DF;|&=~Y0_DF;)", "", t)
    if "_g_rflags" in left or re.search(r"\bF\b", left) or "_g_fundef" in left:
        stats["kept"] += 1
        stats["first_kept"] = stats["first_kept"] or (re.search(r"[^;]*(?:_g_rflags|\bF\b|_g_fundef)[^;]*;", left) or [""])[0]
        return body
    if re.search(r"_g_rflags(\||&=~)", t):  # the direction flag does outlive the function
        t = re.sub(r"return;", "c->rflags=_g_rflags;return;", t)
    stats["rewritten"] += 1
    t = "\n".join(map(_less, t.split("\n")))
    t = FLOAT_COMPARE.sub(lambda m: f"fl_PF=y0_fcmp{m[1]}(_a,_b,3);fl_CF=!y0_fcmp{m[1]}(_a,_b,13);fl_ZF=!y0_fcmp{m[1]}(_a,_b,12);" + "}", t)
    return t.replace("@DECL@", "uint64_t _g_rflags=c->rflags;uint8_t fl_CF=0,fl_PF=0,fl_AF=0,fl_ZF=0,fl_SF=0,fl_OF=0,fl_LT=0;", 1)


def vectors_to_neon(body: str) -> str:
    """Holds each vector register as one Arm vector, so single floats are not moved through integer registers."""
    if re.search(r"_x_\d+(?:\.(?![dq]\[\d\])|\.\w\[\d\](?:[-+*/&|^]|<<|>>)=)|&_x_", body):
        stats["union_kept"] += 1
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


GPR = ("rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15")
KEPT = ("rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15")
SCRATCH = ("rcx", "rdx", "r8", "r9", "r10", "r11")
PARAMETERS = ",".join(f"uint64_t _g_{g}" for g in GPR) + "," + ",".join(f"uint32x4_t p_v{n}" for n in range(4))
CALL = re.compile(r"\b(f_[0-9a-f]+|y0_dispatch|Y0_DISPATCH|y0_trap|y0_fault|y0_cpuid)\(c[,)][^;]*;(@@RET@@)?")


def direct_calls(liftfn: Any, body: str, custom: Any) -> str | None:
    """A function g_x that takes the Intel registers as Arm registers and returns rax, and the plain f_x around it."""
    lines = body.split("\n")
    name = re.fullmatch(r"void f_([0-9a-f]+)\(y0_ctx\* c\)\{", lines[0])
    if not name or lines[-1] != "}" or "&c->xmm" in body:
        return None
    t = re.sub(r"c->(" + "|".join(GPR) + r"|rflags|fundef)\b", r"_g_\1", "\n".join(lines[1:-1]))
    t = REGISTER.sub(r"_x_\1", t)
    if re.search(r"(?<![\w>.])c(?![\w])(?!->)", re.sub(r"(Y0_RETCHECK|y0_rdtsc|y0_set_mxcsr)\(c[,)]", "", CALL.sub("", t))):
        return None
    t = re.sub(r"\breturn;", "@@RET@@", t)
    vectors = sorted({int(n) for n in re.findall(r"\b_x_(\d+)\b", t)})
    changed = [g for g in GPR if re.search(rf"(?:\b_g_{g}{liftfn.ASSIGN}|(?:\+\+|--)_g_{g}\b)", t)]
    changed_v = [n for n in vectors if re.search(rf"\b_x_{n}(?:\.\w+\[[^\]]*\])?{liftfn.ASSIGN}", t)]
    save_v = "".join(f"c->xmm[{n}]=_x_{n};" for n in changed_v)
    scratch = "".join(f"c->{g}=_g_{g};" for g in changed if g in SCRATCH)
    everything = "".join(f"c->{g}=_g_{g};" for g in GPR)
    pass_v = "".join(f"c->xmm[{n}]=" + (f"_x_{n};" if n in vectors else f"y0_xd(p_v{n});") for n in range(4))
    keep_v = "".join(f"c->xmm[{n}]=_x_{n};" for n in changed_v if n > 3)
    arguments = "c," + ",".join(f"_g_{g}" for g in GPR) + "," + ",".join(f"y0_vd(_x_{n})" if n in vectors else f"p_v{n}" for n in range(4))

    def call(m: re.Match[str]) -> str:
        text, target = m[0].removesuffix("@@RET@@"), m[1]
        fast = target.startswith("f_") and target not in custom
        if m[2]:
            if fast:
                return "{" + save_v + scratch + f"return g_{target[2:]}({arguments});" + "}"
            return "{" + everything + pass_v + keep_v + text + "return c->rax;}"
        after_v = "".join(f"_x_{n}=c->xmm[{n}];" for n in vectors if n < 6)
        late = [g for g in SCRATCH if re.search(rf"\b_g_{g}\b", t) and liftfn.live_after(m.string, m.end(), g)]
        after = "".join(f"_g_{g}=c->{g};" for g in late)
        if fast:
            before = "".join(f"c->{g}=_g_{g};" for g in late) + "".join(f"c->xmm[{n}]=_x_{n};" for n in vectors if n < 6 or n in changed_v)
            return "{" + before + f"_g_rax=g_{target[2:]}({arguments});_g_rsp+=8;" + after + after_v + "}"
        if target.startswith("f_") or target in ("y0_trap", "y0_fault", "y0_cpuid"):
            after = "".join(f"_g_{g}=c->{g};" for g in GPR if g not in ("rax", "rsp"))
        return "{" + everything + pass_v + keep_v + text + "_g_rax=c->rax;_g_rsp=c->rsp;" + after + after_v + "}"

    t = CALL.sub(call, t)
    done = "{" + save_v + scratch + "return _g_rax;}"
    t = t.replace("@@RET@@", done).replace("Y0_RETCHECK(c,", "CHECK_RETURN(c,")
    first = "uint64_t _g_rflags=c->rflags;uint32_t _g_fundef=c->fundef;" if "_g_rflags" in t else ""
    first += "".join(f"y0_xmm _x_{n}=" + (f"y0_xd(p_v{n});" if n < 4 else f"c->xmm[{n}];") for n in vectors)
    kept = "".join(f"uint64_t s_{g}=c->{g};" for g in KEPT)
    again = "".join(f"c->{g}=s_{g};" for g in KEPT)
    wrapper = (f"void f_{name[1]}(y0_ctx* c)" + "{" + kept + f"uint64_t a=c->rsp;c->rax=g_{name[1]}(c," + ",".join(f"c->{g}" for g in GPR)
               + "," + ",".join(f"y0_vd(c->xmm[{n}])" for n in range(4)) + ");c->rsp=a+8;" + again + "}")
    return "\n".join([f"NONE uint64_t g_{name[1]}(y0_ctx* restrict c,{PARAMETERS})" + "{", first, t, done, "}", "static " + wrapper])


def mark_vector_memory(body: str) -> str:
    """Names vector-register loads and stores apart (Y0_LDV, Y0_STV), so a build may treat them differently."""
    parts = re.split(r"(?<=;)", body)
    return "".join(re.sub(r"\bY0_(LD|ST)\(", r"Y0_\1V(", x) if re.search(r"\b(_v|_x)_\d", x) else x for x in parts)


def install(liftfn: Any) -> None:
    original = liftfn.promote_regs

    def promote(body: str, abi: bool = False, custom: Any = ()) -> str:
        direct = direct_calls(liftfn, body, custom)
        if direct is None:
            stats["not_direct"] += 1
            return original(body, abi, custom)
        stats["direct"] += 1
        return mark_vector_memory(vectors_to_neon(flags_to_locals(direct)))

    liftfn.promote_regs = promote
