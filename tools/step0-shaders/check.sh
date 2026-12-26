#!/bin/zsh
# check.sh BUILD_DIR PIPELINES.json NAME [PLANTED,MISSES]
# The whole chain on one list of D3D11 pipelines. Results go to BUILD_DIR/out/NAME.
# For part 2b, give it job 3's captured list instead of the made-up one. A PLANTED MISS is a pipeline
# id that is left out of every archive; the loader has to report exactly those and nothing else.
set -u
B="${1:?build dir}" LIST="${2:?pipelines}" NAME="${3:?name}" LEFT="${4:-}"
R="$B/target/release" OUT="$B/out/$NAME" SB="${0:A:h}/no-compile.sb"
TT="$(dirname "$(xcrun -f metal-tt)")"
rm -rf "$OUT"; mkdir -p "$OUT/tt"
bad=0
verdict() { if [[ "$2" == 0 ]]; then print "PASS $1"; else print "FAIL $1"; bad=1; fi }

"$R/h3-convert" "$LIST" "$B/dxbc:$B/dxbc-vertex" "$OUT"; verdict "every shader converts" $?

# Two readers from Apple on every converted file. metal-validate checks the container only; the
# disassembler reads the code. No damaged file is ever given to either: nothing here may crash.
# (--simulate-load is unsupported in Xcode 27.3, even for Apple's own libraries.)
cat > "$OUT/sound.sh" <<'S'
"$1/metal-validate" "$2" && "$1/metal-objdump" --disassemble-all "$2" > /dev/null || echo "REFUSED $2"
S
print -rN -- "$OUT"/lib/*.metallib | xargs -0 -n 1 -P 6 sh "$OUT/sound.sh" "$TT" > "$OUT/validate.log" 2>&1
wrong="$(grep -c '^REFUSED' "$OUT/validate.log")"
verdict "Apple's validator and disassembler accept all $(ls "$OUT/lib" | wc -l | tr -d ' ') files ($wrong refused)" $wrong

# Is Metal's own on-disk cache really out of reach? The same plain request, three ways.
probe() { # label, api, how many it must get (all or none), runner...
  local label="$1" api="$2" want="$3"; shift 3
  "$@" "$R/h3-probe" "$OUT/resolved.json" --api "$api" > "$OUT/probe-$label-$api.log" 2>&1
  local code=$? got="$(grep -a '^got ' "$OUT/probe-$label-$api.log")"
  local ok=1
  [[ "$want" == all && $code == 0 && -n "$got" ]] && ok=0
  [[ "$want" == none && $code == 1 && "$got" == "got 0 of "* ]] \
    && grep -qa "Unable to reach MTLCompilerService" "$OUT/probe-$label-$api.log" && ok=0
  verdict "control, Metal $api calls, $label: ${got:-no answer} (must be $want)" $ok
}
# no-compile.sb without its one cache rule: the compiler is blocked, the cache is not.
LEAKY="$(grep -v 'com\\.apple\\.metal(fe)' "$SB")"
[[ "$(print -r -- "$LEAKY" | wc -l)" -eq $(( $(wc -l < "$SB") - 1 )) ]]; verdict "control: the leaky sandbox lacks exactly one rule" $?
for api in 4 3; do
  probe "nothing blocked, fills the cache" $api all env
  probe "compiler blocked, cache left open" $api all sandbox-exec -p "$LEAKY"
  probe "no-compile.sb" $api none sandbox-exec -f "$SB"
done

# Metal's own checks are on, but told to write complaints down instead of aborting.
MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_ERROR_MODE=nslog \
  "$R/h3-build" "$OUT/resolved.json" "$OUT/m4" --api 4 --leave-out "$LEFT" 2> "$OUT/build-complaints.log"
verdict "Metal 4 archive" $?
grep -v "Metal API Validation Enabled" "$OUT/build-complaints.log"; verdict "Metal's checks have no complaint" $(( ! $? ))
"$R/h3-build" "$OUT/resolved.json" "$OUT/m3" --api 3 --leave-out "$LEFT"; verdict "older-calls archive" $?
"$TT/metal-tt" -arch "$("$TT/metal-arch")" -platform_version macos 27.0 27.3 \
  "$OUT/m4/pipelines.mtl4-json" -o "$OUT/tt/pipelines.mtl4archive" > "$OUT/tt.log" 2>&1
verdict "Apple's metal-tt builds the same list" $?
# The loaders open an archive only if it matches the checksum written beside it when it was built.
shasum -a 256 "$OUT/tt/pipelines.mtl4archive" | cut -d' ' -f1 > "$OUT/tt/pipelines.mtl4archive.sha256"

load() { # label, archive, api, planted misses, runner...
  local label="$1" archive="$2" api="$3" planted="$4"; shift 4
  "$@" "$R/h3-load" "$OUT/resolved.json" "$archive" "$OUT/load-$label.json" --api "$api" > "$OUT/load-$label.log" 2>&1
  python3 -I - "$OUT/load-$label.json" "$planted" <<'P'
import json, sys
r = json.load(open(sys.argv[1]))
want = sorted(i for i in sys.argv[2].split(",") if i)
got = sorted(m.split(":")[0] for m in r["missing"])
print(f"     {r['loaded']} of {r['asked']} loaded, {len(got)} missing, {r['total_ms']:.0f} ms, longest {r['longest_ms']:.2f} ms")
sys.exit(not (got == want and r["loaded"] == r["asked"] - len(want) > 0))
P
  verdict "$label: all ready-built ones load, exactly the ${#${(s:,:)planted}} planted misses fail" $?
}
load metal4-sandboxed "$OUT/m4/pipelines.mtl4archive" 4 "$LEFT" sandbox-exec -f "$SB"
load metaltt-sandboxed "$OUT/tt/pipelines.mtl4archive" 4 "$LEFT" sandbox-exec -f "$SB"
load older-sandboxed "$OUT/m3/pipelines.binaryarchive" 3 "$LEFT" sandbox-exec -f "$SB"
load metal4-compiler-reachable "$OUT/m4/pipelines.mtl4archive" 4 "$LEFT" env
load older-compiler-reachable "$OUT/m3/pipelines.binaryarchive" 3 "$LEFT" env
# Last, with nothing left out: every shader has to get through the GPU compiler and load.
"$R/h3-build" "$OUT/resolved.json" "$OUT/all" --api 4; verdict "Metal 4 archive of the whole list" $?
load whole-list-sandboxed "$OUT/all/pipelines.mtl4archive" 4 "" sandbox-exec -f "$SB"
(( bad )) && print "RESULT: FAIL" || print "RESULT: PASS"
exit $bad
