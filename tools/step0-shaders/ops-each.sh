#!/bin/zsh
# ops-each.sh WORK_DIR H3-REPLAY COUNT
# Which clears, copies and resolves make Apple's driver compile something? Each one runs alone in an app
# that has never run, with nothing blocked, so nothing can abort. Number 999 does nothing: the baseline.
# Eight at a time, with one look at the system log at the end. Writes WORK_DIR/summary.json.
set -u
W="${1:A}" PROGRAM="${2:A}" COUNT="$3" HERE="${0:A:h}"
mkdir -p "$W"
SINCE="$(date '+%Y-%m-%d %H:%M:%S')"
one() {
  local app="$("$HERE/fresh-app.sh" make "$W" "$PROGRAM")"
  "$app/Contents/MacOS/probe" ops "$W/$1.json" --only "$1" > "$W/$1.log" 2>&1 &
  local pid=$!; wait $pid
  print "$1 $pid $?" > "$W/$1.run"
}
for n in {0..$((COUNT - 1))} 999; do
  one $n &
  (( (n + 1) % 8 == 0 )) && wait
done
wait; sleep 1
/usr/bin/log show --start "$SINCE" --style compact \
  --predicate 'process == "probe" AND eventMessage CONTAINS "Metal Compiling Shader"' > "$W/compiles.txt"
python3 -I - "$W" <<'P'
import json, pathlib, re, sys
w = pathlib.Path(sys.argv[1])
pids = re.findall(r"probe\[(\d+):.*Metal Compiling Shader$", (w / "compiles.txt").read_text(), re.M)
rows = []
for run in sorted(w.glob("*.run"), key=lambda p: int(p.stem)):
    n, pid, code = run.read_text().split()
    got = json.loads((w / f"{n}.json").read_text())
    what = f"{got[0]['api']}: {got[0]['group']}, {got[0]['what']}" if got else "device and queue only"
    rows.append({"number": int(n), "what": what, "exit": int(code), "compiles": pids.count(pid)})
    print(f"{n:>4}  exit {code}  compiles {pids.count(pid)}  {what}")
(w / "summary.json").write_text(json.dumps(rows, indent=1))
P
