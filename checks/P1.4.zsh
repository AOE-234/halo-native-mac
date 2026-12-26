#!/bin/zsh
# Check for P1.4, the loader and the Windows functions (docs/plan.md, M1). Exit 0 means everything below passed.
# usage: checks/P1.4.zsh [TARGET_DIR]      needs: build/step0-reference (the player's own files, only read)
# Takes well under a minute. Nothing here is expected to crash: every stop it asks for is a plain exit.
set -eu -o pipefail
source ${0:A:h}/lib/common.zsh
here=${0:A:h:h}
main=$(git -C $here rev-parse --path-format=absolute --git-common-dir); main=${main:h}
target=${1:-$main/build/p1-4/target}; mkdir -p $target; target=${target:A}
game="$main/build/step0-reference/Library/Halo The Master Chief Collection"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=$target CARGO_NET_OFFLINE=true
step() { print -r -- "== $*" }
fail() { print -r -- "FAILED: $*"; exit 1 }
before=$(reports)
tmp=$(mktemp -d); trap 'rm -rf $tmp' EXIT
print "commit $(git -C $here rev-parse HEAD), $(git -C $here status --porcelain | wc -l | tr -d ' ') uncommitted paths"

# Until the integrator adds the two crates to the workspace, a copy of Cargo.toml has them.
work=$here
if ! grep -qE '^ *"crates/hn-win32"' $here/Cargo.toml; then
  work=$tmp/ws; mkdir -p $work/crates
  sed -E 's|# ("crates/hn-(image\|win32)",)|\1|' $here/Cargo.toml > $work/Cargo.toml
  cp $here/Cargo.lock $work/
  for crate in $here/crates/*(/); do ln -s $crate $work/crates/; done
fi
cd $work

step "format, clippy, tests"
cargo fmt -p hn-image -p hn-win32 -- --check
cargo clippy -p hn-image -p hn-win32 --all-targets -- -D warnings 2>&1 | tail -3
# "timeout" is a guard against a test that waits for ever.
timeout 100 cargo test -p hn-image -p hn-win32 2>&1 | grep -E '^test |FAILED|panicked|error' | tee $tmp/tests
! grep -qE 'FAILED|panicked|error' $tmp/tests || fail "a test"
[[ $(grep -c '^test .* ok$' $tmp/tests) -ge 11 ]] || fail "tests are missing"
cargo build -p hn-win32 --example load_game 2>&1 | tail -1
load=$target/debug/examples/load_game

step "halo3.dll and its five companions at their fixed addresses"
files=("$game"/MCC/Binaries/Win64/bink2w64.dll "$game"/halo3/waves/{WavesLibDLL,L360,Q10,WaveShell-Xbox}.dll "$game"/halo3/halo3.dll)
mkdir $tmp/images; mkfifo $tmp/hold
$load --wait --dump $tmp/images $files < $tmp/hold > $tmp/loaded & pid=$!
exec 9> $tmp/hold
for i in {1..200}; do grep -qx ready $tmp/loaded && break; kill -0 $pid 2>/dev/null || break; sleep 0.1; done
cat $tmp/loaded
grep -qx ready $tmp/loaded || fail "loading"
grep -qE '^halo3.dll .* 45792 addresses moved, 403 imports \(28 delayed\)' $tmp/loaded || fail "halo3.dll: other numbers"

step "no memory that can be written and run, in the live process"
vmmap $pid > $tmp/vmmap
exec 9>&-
wait $pid || fail "the loader's exit"
# START-END [sizes] CURRENT/MAX: only the first three letters are what a page allows.
regions=$(grep -cE ' [r-][w-][x-]/[r-][w-][x-] ' $tmp/vmmap) || fail "vmmap said nothing"
ours=$(grep -E ' 5a[0-9a-f]{10}-5[ab][0-9a-f]{10} ' $tmp/vmmap | grep -cE ' [r-][w-][x-]/') || fail "vmmap shows no game memory"
bad=$(grep -cE ' [r-]wx/' $tmp/vmmap) || true
run=$(grep -E ' 5a[0-9a-f]{10}-' $tmp/vmmap | grep -cE ' [r-][w-]x/') || true
print "$regions regions, $ours of them game memory; writable and executable: $bad; game memory that is executable: $run"
[[ $bad == 0 && $run == 0 ]] || fail "executable memory"
grep -E ' 5a[0-9a-f]{10}-' $tmp/vmmap | head -12

step "every byte of the images, worked out a second time from the files"
python3 -I - $tmp/images $files <<'PY'
import struct, sys, os
folder, files = sys.argv[1], sys.argv[2:]
u16 = lambda b, o: struct.unpack_from("<H", b, o)[0]
u32 = lambda b, o: struct.unpack_from("<I", b, o)[0]
u64 = lambda b, o: struct.unpack_from("<Q", b, o)[0]
for n, path in enumerate(files):
    b = open(path, "rb").read()
    base = 0x5A0000000000 + (n + 1) % len(files) * 0x8000000   # the engine is last and gets slot 0
    pe = u32(b, 0x3C); opt = pe + 24; size = u32(b, opt + 56); prefer = u64(b, opt + 24)
    m = bytearray(size); m[:u32(b, opt + 60)] = b[:u32(b, opt + 60)]
    first = opt + u16(b, pe + 20)
    for i in range(u16(b, pe + 6)):
        vs, va, rs, ro = struct.unpack_from("<IIII", b, first + 40 * i + 8)
        k = min(vs, rs) if vs else rs
        m[va:va + k] = b[ro:ro + k]
    where = lambda d: (u32(b, opt + 112 + 8 * d), u32(b, opt + 116 + 8 * d))
    at, left = where(5); moved = 0
    while left > 0:
        page, length = u32(m, at), u32(m, at + 4)
        for e in range(at + 8, at + length, 2):
            kind, off = u16(m, e) >> 12, u16(m, e) & 0xFFF
            assert kind in (0, 10), kind
            if kind:
                struct.pack_into("<Q", m, page + off, u64(m, page + off) - prefer + base); moved += 1
        at += length; left -= length
    # What the loader fills in: import slots and the thread index.
    skip = set()
    def slots(names, table):
        while u64(m, names):
            skip.update(range(table, table + 8)); names += 8; table += 8
    d = where(1)[0]
    while u32(m, d + 12):
        slots(u32(m, d) or u32(m, d + 16), u32(m, d + 16)); d += 20
    d = where(13)[0]
    while d and u32(m, d + 4):
        slots(u32(m, d + 16), u32(m, d + 12)); d += 32
    if where(9)[0]:
        t = u64(m, where(9)[0] + 16) - base; skip.update(range(t, t + 4))
    got = open(os.path.join(folder, os.path.basename(path).lower()), "rb").read()
    assert len(got) == size
    wrong = [] if got == m else [i for i in range(size) if got[i] != m[i] and i not in skip]
    print(f"{os.path.basename(path)}: {size} bytes, {moved} moved, {len(skip) // 8} slots filled, {len(wrong)} bytes wrong")
    assert not wrong, hex(wrong[0])
PY

step "each unfinished import of halo3.dll stops with exit 70 and its own name"
stops=(${(f)"$(sed -n 's/^stop //p' $tmp/loaded)"})
for stop in $stops; do
  code=0; $load --stop "${stop%%!*}" "${stop#*!}" > $tmp/out 2> $tmp/err || code=$?
  [[ $code == 70 && $(<$tmp/err) == "stop 70: unfinished function $stop"* ]] || fail "$stop: exit $code, $(<$tmp/err)"
done
print "$#stops of $#stops"
for one in "--unknown-target:unknown call target" "--wrong-rsp:game code came back with rsp"; do
  code=0; $load ${one%%:*} 2> $tmp/err || code=$?
  print "exit $code, $(<$tmp/err)"
  [[ $code == 70 && $(<$tmp/err) == "stop 70: ${one#*:}"* ]] || fail "$one"
done

step "licences, libraries, network"
cargo tree -p hn-win32 -e normal,build,dev --prefix none --no-dedupe --format '{p}|{l}' | sort -u | sed 's/ (.*|/|/' | tee $tmp/tree
# Ours, then others' by name and licence, as in NOTICES.md. Nothing of one game (hn-h3) belongs under the Windows functions.
ours='^hn-(abi|audio|image|input|math|mcc|turn|win32) '
others='ab_glyph|ab_glyph_rasterizer|bitflags|block2|dispatch2|libc|objc2|objc2-core-foundation|objc2-encode'
others+='|objc2-foundation|objc2-game-controller|owned_ttf_parser|ttf-parser'
licences='MIT|Apache-2.0|MIT OR Apache-2.0|Zlib OR Apache-2.0 OR MIT'
! grep -vE "$ours|^($others) [^|]*\\|($licences)\$" $tmp/tree || fail "a crate that is not expected"
for file in $here/crates/hn-win32/c/*.[ch]; do
  head -1 $file | grep -qE "^// (From decanter.*\(MIT, see LICENSE and README.md\)|What the borrowed C|Ours: )" || fail "$file does not say where it is from"
done
grep -q '^MIT License' $here/crates/hn-win32/c/LICENSE || fail "no licence text"
! grep -rnwE 'L?GPL|GNU (Lesser )?General Public' $here/crates/hn-{image,win32} || fail "GPL or LGPL"
[[ $(lipo -archs $load) == arm64 ]] || fail "not arm64 only"
otool -L $load | tail -n +2
! otool -L $load | tail -n +2 | grep -vE '^[[:space:]]+(/usr/lib/|/System/Library/)' || fail "a library that is not macOS's own"
nm -u $load > $tmp/undefined
! grep -E '^ *_(socket|connect|bind|listen|accept|send|sendto|recv|recvfrom|getaddrinfo|gethostbyname|nw_.*|CFSocket.*|CFStream.*)$' $tmp/undefined || fail "network functions"
print "no network function among $(wc -l < $tmp/undefined | tr -d ' ') from macOS"

step "nothing of Halo 3 in shared code (plan 6)"
python3 -I $here/tools/halo3-only/scan.py $here || fail "Halo 3 offsets, map names or shader names in shared code"

step "crash reports"
sleep 5 # macOS writes them a moment later
new=$(comm -13 <(print -r -- $before) <(reports))
print -r -- "new reports from any program: ${new:-none}"
! print -r -- $new | grep -qE '^(hn|load_game|windows|loader|clang|rustc|cargo|MTLCompilerService|gpuEvent)' || fail "one of ours crashed"
print "P1.4 PASSED"
