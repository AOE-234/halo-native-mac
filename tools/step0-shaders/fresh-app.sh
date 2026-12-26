#!/bin/zsh
# fresh-app.sh make WORK_DIR PROGRAM             prints the path of a brand-new .app around PROGRAM
# fresh-app.sh run APP OUT_PREFIX PROFILE ARGS... runs it; PROFILE is a sandbox file, or - for none
# A new app has a bundle ID that has never been used, so Metal has no cache for it (command-line
# programs share one, which can hide a compile). No window, no Dock icon.
# A run leaves OUT_PREFIX.log and OUT_PREFIX.compiler.txt, whose second line counts the shaders the
# program had compiled: Metal logs "Metal Compiling Shader" for each, its own small programs included.
# (A sandbox "with report" rule sees none of them, even for a program that compiles 391 pipelines.)
# Exit code: the program's own. 2 if macOS' log could not be read: the second line is then "compiles: ERROR".
# A signal to this script (a caller's time limit) ends the program too; the second line is then "compiles: TIMEOUT" or
# "compiles: STOPPED".
set -u
if [[ "${1:-}" == make ]]; then
  W="${2:A}" ID="local.halonative.job2b.$(date +%s).$$.$RANDOM$RANDOM"
  C="$W/apps/$ID.app/Contents"
  [[ -e "$C" || -e "$(getconf DARWIN_USER_CACHE_DIR)$ID" ]] && { print -u2 "STOPPED: $ID has run before"; exit 2 }
  mkdir -p "$C/MacOS"; cp -c "$3" "$C/MacOS/probe" 2>/dev/null || cp "$3" "$C/MacOS/probe" || exit 2
  print -r -- "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>$ID</string><key>CFBundleExecutable</key><string>probe</string><key>CFBundlePackageType</key><string>APPL</string><key>LSUIElement</key><true/></dict></plist>" > "$C/Info.plist"
  print -r -- "$W/apps/$ID.app"
  exit 0
fi
[[ "${1:-}" == run ]] || { print -u2 "usage: fresh-app.sh make|run ..."; exit 2 }
APP="${2:A}" OUT="${3:A}" SB="$4"; shift 4
box=(); [[ "$SB" == - ]] || box=(sandbox-exec -f "$SB")
CACHE="$(getconf DARWIN_USER_CACHE_DIR)${APP:t:r}/com.apple.metal"
kept() { find "$CACHE" -name 'functions*.data' -exec stat -f %z {} + 2>/dev/null | awk '{s += $1} END {print s + 0}' }
pid=
stop() { # exit code
  if [[ -n $pid ]]; then
    kill -TERM $pid 2>/dev/null
    for i in {1..50}; do kill -0 $pid 2>/dev/null || break; sleep 0.1; done
    kill -KILL $pid 2>/dev/null
  fi
  # Callers read the second line to say what happened: there has to be one.
  local what=STOPPED; [[ $1 != 142 ]] || what=TIMEOUT
  print -rl -- "${APP:t:r}, stopped by a signal, profile ${SB:t}, exit $1" "compiles: $what" > "$OUT.compiler.txt"
  exit $1
}
trap 'stop 129' HUP
trap 'stop 130' INT
trap 'stop 142' ALRM
trap 'stop 143' TERM
# The log's clock and ours differ by a little, and ours is cut to whole seconds: start a second early.
before="$(kept)" since="$(date -v-1S '+%Y-%m-%d %H:%M:%S')"
$box "$APP/Contents/MacOS/probe" "$@" > "$OUT.log" 2>&1 &
pid=$!; ran=$pid; wait $pid; code=$?
pid=
sleep 1 # the log is written a moment later
if /usr/bin/log show --start "$since" --style compact \
    --predicate "processID == $ran AND eventMessage CONTAINS \"Metal Compiling Shader\"" > "$OUT.compiles.txt" 2> "$OUT.logshow.txt"; then
  compiles=$(grep -c ' Metal Compiling Shader' "$OUT.compiles.txt")
else
  compiles=ERROR
fi
{
  print "${APP:t:r}, process $ran, profile ${SB:t}, exit $code"
  print "compiles: $compiles"
  print "bytes of GPU code in this app's Metal cache: $before before, $(kept) after"
} > "$OUT.compiler.txt"
if [[ $compiles == ERROR ]]; then
  print -u2 -r -- "STOPPED: macOS' log could not be read, compiles not counted: $(head -c 300 "$OUT.logshow.txt")"
  exit 2
fi
rm -f "$OUT.logshow.txt"
exit $code
