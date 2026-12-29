# For checks/final-gate.zsh alone: what it tests, whether that stays the same, what it leaves out, and the buttons it plays. `source` it.
# It uses the names that final-gate.zsh sets: here, W, logs, app, program, recorder, fail, pass, self.

# All copies of the project build, delete and test the one app in build/final. Only one of them may at a time, from the
# first look at it to the last: otherwise a PASS can stand below a commit that was never tested.
alone() {
  [[ -z ${HN_GATE_ALONE:-} ]] || return 0
  local code=0
  /usr/bin/lockf -k -t 0 $W/gate.lock env HN_GATE_ALONE=1 $self "$@" || code=$?
  (( code != 75 )) || fail "another copy of the project is testing this app: $(cat $W/gate.txt 2>/dev/null)"
  exit $code
}
# Everything in this copy that the program and its pipelines are made of, committed or not.
sources() {
  ( cd $here && git ls-files -z --cached --others --exclude-standard -- crates offline Cargo.toml Cargo.lock |
      sort -zu | xargs -0 shasum -a 256 2>/dev/null ) | shasum -a 256 | cut -c1-64
}
# The app as it lies there: both programs byte for byte, every other file by name, size and time.
identity() {
  { shasum -a 256 $program $recorder 2>&1
    find $app -type f -exec stat -f '%N %z %m' {} + 2>&1 | sort } | shasum -a 256 | cut -c1-64
}
built_from() { print -rl -- $(sources) $(identity) > $W/built-from }
# The app is the one that part_build made from this copy's sources, and nobody has touched it since.
same_app() {
  [[ -s $W/built-from ]] || fail "nobody knows what $app was built from: checks/final-gate.zsh build"
  local was=(${(f)"$(<$W/built-from)"})
  [[ $was[1] == $(sources) ]] || fail "$app was built from other sources than this copy has: checks/final-gate.zsh build"
  [[ $was[2] == $(identity) ]] || fail "$app is not the one that was built, or it was changed during this run"
}
installed() {
  local there="$HOME/Desktop/Games/Halo Native.app/Contents/MacOS/Halo Native"
  [[ -f $there ]] || { print "installed: no app in ~/Desktop/Games"; return 0 }
  cmp -s $there $program && print "installed: the same program" || print "installed: another program than the one tested here"
}

# A match on a Mac that is too slow to judge it ends with 3: neither passed nor a fault of the app. Nothing else may.
# steady NAME LOG PICTURE...: what steady.py says of a player who stands still.
steady() {
  local code=0
  python3 -I $here/checks/steady.py "${@:2}" || code=$?
  (( code != 3 )) || { print -r -- "NOT JUDGED: $1"; exit 3 }
  (( code == 0 )) || fail "$1: see the line above"
}
# ended NAME COMMAND...: runs it, and keeps NAME in the caller's `slow` or `bad` if it did not pass.
ended() {
  local code=0
  "${@:2}" || code=$?
  case $code in
    0) ;;
    3) if [[ $1 == (games|*-still) ]]; then slow+=($1); else bad+=($1); fi ;;
    *) bad+=($1) ;;
  esac
}
# For `all`. begin NAME COMMAND...: beside the others, unless it has passed with this very app. collect NAME: waits for it,
# shows what it said and keeps the receipt. times: how long each took, waiting for a free place among it.
typeset -A begun
begin() {
  local name=$1; shift
  if [[ -e $passed/part-$name ]]; then print "passed before, with this very app: $name"; return 0; fi
  ( local code=0 since=$SECONDS
    "$@" || code=$?
    print $(( SECONDS - since )) > $passed/time-$name
    exit $code ) > $logs/part-$name.txt 2>&1 &
  local id=$!
  begun[$name]=$id
}
collect() {
  local was="$bad|$slow" id=$begun[$1]
  unset "begun[$1]"
  ended $1 wait $id
  print -r -- "== $1"; cat $logs/part-$1.txt
  [[ "$bad|$slow" != $was ]] || : > $passed/part-$1
}
times() {
  local file
  print "MINUTES, side by side, so together more than the round:"
  for file in $passed/time-*(N); do printf '  %5.1f  %s\n' $(( $(<$file) / 60.0 )) ${${file:t}#time-}; done
  printf '  %5.1f  this run in all\n' $(( SECONDS / 60.0 ))
}
judged_all() { # what
  (( $#slow )) || return 0
  print -r -- "NOT JUDGED, so $1 has not passed: $slow. The Mac was too slow. Once more: the same command"
  exit 3
}

# unchecked PART...: the last lines of every run. What this run did not look at, by name, whatever it found elsewhere.
unchecked() {
  local ran=" $* " part left=()
  print "NOT CHECKED in this run:"
  for part in software archives recordings games saves random; do [[ $ran == *" $part "* ]] || left+=($part); done
  (( ! $#left )) || print -r -- "- parts left out: $left"
  if [[ $ran == *" random "* ]]; then
    sed -n 's/^LEFT OUT/- left out/p' $logs/plan.txt
    print -r -- "- maps of the changed games: $(grep -c . $passed/matches || true) of the $(grep -c . $passed/plan/matches) in the plan were played"
  fi
  if [[ $ran == *" software "* ]]; then
    print -r -- "- tests left out by their own mark: ${(j:, :)${(f)"$(sed -n 's/^test \(.*\) \.\.\. ignored.*/\1/p' $logs/tests.log)"}}"
  fi
  print -r -- "- the original game: only Halo 3, Guardian, two players, 2,000 steps. Of its pictures only the average of squares, so
  small things (a crosshair, a filter) could be wrong. The six other games were compared with nothing
- sound: at most that there was some. Whether it is the right one, clean and in time needs ears
- pace: nothing here is timed (SCREEN-120HZ.zsh), and Halo CE and Halo 2 count their steps by the clock
- the pictures in $W/frames: somebody has to look at them
- the lobby's window, the pause menu's buttons, real controllers and their settings in a match, rumble
- leaving with Cmd-Tab, sleep, cables, a real log-out, a power cut, an hour of play, the first start after a macOS update"
  [[ $(git -C $here config core.hooksPath) == *.githooks ]] ||
    print -r -- "- commits: the git hooks (game files, the sealed referee, pushes) are not in force: tools/install-hooks.zsh, with the player's yes"
}

# The four players' script, with Y pressed for a quarter of a second at a few steps: Y leaves an opening film.
# More steps after the file: player 1 presses View there.
part_script() { # file [step...]
  python3 -I - $reference/input-4p.csv $@ <<'P'
import sys
rows, held = [], {}
for line in open(sys.argv[1]):
    if line[0] != "#":
        t, seat, rest = line.strip().split(",", 2)
        rows.append((int(t), int(seat), rest))
rows.sort(key=lambda r: r[0])
out, presses = list(rows), [150, 300, 450, 600]
for seat in range(4):
    for t in presses:
        last = [r[2] for r in rows if r[1] == seat and r[0] <= t + 15]
        out = [r for r in out if not (r[1] == seat and t <= r[0] <= t + 15)]
        out += [(t, seat, "32768,0,0,0,0,0,0"), (t + 15, seat, last[-1] if last else "0,0,0,0,0,0,0")]
for t in map(int, sys.argv[3:]):
    last = [r[2] for r in out if r[1] == 0 and r[0] <= t + 15]
    out = [r for r in out if not (r[1] == 0 and t <= r[0] <= t + 15)]
    out += [(t, 0, "32,0,0,0,0,0,0"), (t + 15, 0, last[-1] if last else "0,0,0,0,0,0,0")]
out.sort(key=lambda r: r[0])
open(sys.argv[2], "w").write("# input-4p.csv with Y at " + str(presses) + ", View at " + str(sys.argv[3:]) + "\n" + "".join(f"{t},{s},{r}\n" for t, s, r in out))
P
}
# One player: Y and A by turns leave the film, View changes the graphics, and then nobody presses anything.
part_still() { # file
  local t
  { print "0,0,0,0,0,0,0,0,0"
    for t in 150 300 450 600 750; do print "$t,0,32768,0,0,0,0,0,0\n$((t + 15)),0,0,0,0,0,0,0,0\n$((t + 75)),0,4096,0,0,0,0,0,0\n$((t + 90)),0,0,0,0,0,0,0,0"; done
    print "950,0,32,0,0,0,0,0,0\n965,0,0,0,0,0,0,0,0"
  } > $1
}
