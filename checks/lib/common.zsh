# Shared by the checks and tools: `source` it. Only functions and patterns, nothing runs.

# Every report macOS has written, in the user's folder and in the system's (GPU restarts and Apple's compiler service
# report there). One file name per line.
reports() {
  ls ~/Library/Logs/DiagnosticReports ~/Library/Logs/DiagnosticReports/Retired \
    /Library/Logs/DiagnosticReports /Library/Logs/DiagnosticReports/Retired 2>/dev/null |
    grep -E '\.(ips|crash|spin|hang)$' | sort -u || true
}

# new_reports BEFORE: the reports that are there now and were not in BEFORE ($(reports)).
new_reports() { comm -13 <(print -r -- "$1") <(reports) }

# Names that can be ours, for scripts that let other programs' reports pass.
HN_OUR_REPORTS='probe|halo|hn[-_]|boot_|stage|metal|MTLCompiler|gpu|rustc|cargo'
our_reports() { grep -iE "$HN_OUR_REPORTS" || true }

# clean_metal_cache APP: the Metal cache of one app copy made by fresh-app.sh. Anything else, an empty name included, is
# left alone: the folder above holds every program's cache. HN_KEEP_METAL_CACHE=1 keeps it.
clean_metal_cache() {
  local id=${${1:-}:t:r} caches
  [[ -z ${HN_KEEP_METAL_CACHE:-} && $id == local.halonative.job2b.* ]] || return 0
  caches=$(getconf DARWIN_USER_CACHE_DIR)
  [[ -n $caches ]] || return 0
  rm -rf "$caches$id"
}

# no_network FILE: fails and prints what it found if the program asks macOS for a way to the network.
HN_NETWORK='(^|[[:space:]])_(socket|connect|connectx|bind|listen|accept|send|sendto|sendmsg|recv|recvfrom|recvmsg|getaddrinfo|gethostbyname|nw_[A-Za-z0-9_]+|CFSocket[A-Za-z0-9_]*|CFStream[A-Za-z0-9_]*|NSURLSession[A-Za-z0-9_]*|OBJC_(CLASS|METACLASS)_\$_NSURLSession[A-Za-z0-9_]*|SCNetwork[A-Za-z0-9_]*)(\$[A-Za-z0-9_$]*)?$'
no_network() {
  local symbols
  symbols=$(nm -u "$1") || { print -r -- "nm failed on $1"; return 1 }
  # Not "! grep": set -e does not stop the caller for a line that begins with "!".
  if grep -E "$HN_NETWORK" <<< "$symbols"; then return 1; fi
}

# licences_ok FILE: FILE is from `cargo tree --prefix none --format '{p}|{l}'`. Outside crates need a licence, and none
# may be GPL, LGPL or AGPL.
licences_ok() {
  [[ -s $1 ]] || { print -r -- "no crate list in $1"; return 1 }
  if grep -v '^hn-' "$1" | grep -E '\|(null)?( \(\*\))?$|GPL'; then return 1; fi
}
# The same for `cargo metadata --format-version 1` on standard input. Metadata names the crates of every system, so here
# one free choice among several ("MIT OR LGPL-2.1") is enough.
metadata_licences_ok() {
  python3 -I -c '
import json, sys
outside = [p for p in json.load(sys.stdin)["packages"] if p["source"] is not None]
bad = [(p["name"], p["license"]) for p in outside
       if not p["license"] or all("GPL" in side for side in p["license"].replace("/", " OR ").split(" OR "))]
print(len(outside), "outside crates; GPL, LGPL, AGPL or without a licence:", bad or "none")
sys.exit(bool(bad) or not outside)'
}

# heard ENGINE LOG: fails, and says why, if the match in LOG wrote no sound that can be heard. Muted runs count too: hn-app
# ends the "played" line with "heard WAY: N frames, loudest X, N gaps + ...". Only the game's own way counts, because the
# films of Halo CE and Halo 2 go another way than the match. 0.001 is 60 dB below full level. 24,000 frames are
# half a second.
heard() {
  local way line
  case $1 in halo1) way='WASAPI' ;; halo2) way='waveOut [12]' ;; *) way='XAudio2' ;; esac
  line=$(grep '^played ' "$2" | tail -1)
  awk -v way="^$way\$" '
    { n = split(substr($0, index($0, "; heard ") + 8), ways, " [+] ")
      if (!index($0, "; heard ")) n = 0
      for (i = 1; i <= n; i++) if (split(ways[i], part, ": ") == 2 && part[1] ~ way) {
        split(part[2], word, "[ ,]+") # N frames loudest X N gaps
        if (word[1] >= 24000 && word[4] > 0.001) good = 1
      } }
    END { exit !good }' <<< "$line" || { print -r -- "silent: ${line##*; heard }"; return 1 }
}

# speed_ok FILE LOW HIGH: `solo_better` in FILE, which tools/step0-tso-6b/quick.py wrote, is there and lies in the range.
speed_ok() {
  awk -v low=$2 -v high=$3 '/^solo_better/ {seen = 1; bad = $2 < low || $2 > high} END {exit !seen || bad}' "$1"
}

# A cloned warm-target still names the folder it was built in, inside out/modules, and then does not build.
clean_warm_modules() {
  [[ -n ${1:-} && -d $1 ]] || return 0
  find "$1" -type d -path '*/out/modules' -prune -exec rm -rf {} +
}
# clone_warm WARM TARGET: TARGET as a clone of WARM, if it is not there yet.
clone_warm() {
  [[ -d $2 ]] && return 0
  cp -cR "$1" "$2" && clean_warm_modules "$2"
}

# copy_worktree FROM TO: the files of the working tree as they are now, committed or not. Ignored files stay behind.
copy_worktree() {
  ( cd "$1" && git ls-files -z --cached --others --exclude-standard |
      while IFS= read -r -d '' file; do [[ ! -e $file && ! -L $file ]] || print -rn -- "$file"$'\0'; done |
      tar --null -T - -cf - ) | tar -xf - -C "$2"
}

# The name of a game the player is playing, or nothing. Copies inside halo-native are our own test runs.
HN_GAMES='/Desktop/Games/|Halo Couch\.app/|/[Ss]team[Aa]pps/|(^|/)(HaloCouch|SmashCouchNativeMetal|BO2Couch|steam_osx|RobloxPlayer|wine64|wine64-preloader|wineserver|Ryujinx)$'
busy_games() {
  local found
  found=$(ps -axo comm= | grep -v '/halo-native/' | grep -E "$HN_GAMES" || true)
  [[ -n $found ]] || return 1
  print -r -- ${found%%$'\n'*}
}

# app_pid APP: the one running program of an app copy. Not fresh-app.sh, which has the app's path among its words.
app_pid() {
  local pids=($(pgrep -f "^$1/Contents/MacOS/probe"))
  (( $#pids == 1 )) || return 1
  print -r -- $pids
}

# sounded ENGINE LOG: fails if the match in LOG was silent. `heard` measures how loud the game's own sound was; an app that
# does not say that yet at least tells how often its sound output worked.
sounded() {
  if (( $+functions[heard] )); then heard "$@"; return; fi
  if grep -m1 -o 'sound TurnReport { passes: 0,' "$2"; then return 1; fi
}

# moves LOG: fails if the picture stood still. hn-app says every five seconds how many pictures there were; Halo CE and
# Halo 2 count their steps by the clock, so a frozen game would otherwise reach its last step and end well. The slowest
# five seconds of the 27 sample matches had 131 new pictures. Five without one are allowed, but not at the end: Halo 2 says
# that it plays while it still loads its opening film.
moves() {
  awk '/^\[app\] [0-9]+ s: / {
      playing = $4 ~ /^Playing/; pictures = $(NF - 1)
      if (playing && before != "" && pictures - before < 5) {if (still) {print still; bad = 1}; still = "stood still: " $0}
      else still = ""
      before = playing ? pictures : ""
    } END {if (still && !bad) {print still; bad = 1}; exit bad}' "$1"
}

# judged ENGINE LOG: what every match has to show besides its good end, whichever check played it. Says what is wrong.
judged() {
  local bad=0
  if grep -m1 MISSING "$2"; then bad=1; fi
  if grep -m1 -oE 'graphics errors [1-9][0-9]*' "$2"; then bad=1; fi
  moves "$2" || bad=1
  sounded "$1" "$2" || bad=1
  return $bad
}
