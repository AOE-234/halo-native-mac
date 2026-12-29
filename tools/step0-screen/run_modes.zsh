#!/bin/zsh
# Every full-screen mode in turn, three rounds, so a change on the Mac hits all modes alike.
#   run_modes.zsh [ROUNDS=3] [SECONDS=25] [IDLE=120] [WAIT_FOR_IDLE=3600]
# Waits for an unused screen WITHOUT holding the lock, then takes the lock for one run at a time.
# A run the player interrupts is kept under its own name and done again later. Start it again to carry on.
set -u
rounds=${1:-3} seconds=${2:-25} idle=${3:-120} patience=${4:-3600}
root=$HOME/Desktop/Projects/halo-native/build/step0-screen
app=$root/target/release/step0-screen
lock="$HOME/bin/build-lock.zsh"
modes=(
  "space yes link 3"       "space no link 3"
  "borderless yes link 3"  "borderless no link 3"
  "space yes next 3"       "space no next 3"
  "space yes link 2"       "space no link 2"
  "space yes minimum 3"    "space no transaction 3"
)
mkdir -p $root/runs
mkdir -p $root/validation
give_up=$(( $(date +%s) + patience ))
wait_for_screen() {
  local why
  until why=$($app gate $idle); do
    if (( $(date +%s) >= give_up )); then
      print "STOPPED before $1 after waiting ${patience}s: $why"
      exit 3
    fi
    sleep 5
  done
}
# The screen is not taken over and over for runs that cannot succeed.
failures=0
may_fail_again() {
  (( ++failures < 5 )) || { print "STOPPED: five runs did not count, see the reasons above"; exit 4 }
}
# First two short live runs with Metal's own checks on. A broken rule is written to the log instead of
# crashing the program (the player: no crashes), so any line we do not know fails the run and stops everything.
known='Metal (API|GPU) Validation Enabled$|^Exclusive: once this starts|^display link: preferredFrameLatency|^not this screen: |^wrote /|^(space|borderless)-[a-z]+-[a-z]+-[23] \| this run \||^NOT (STARTED|COUNTED): '
for pace in link next; do
  log=$root/validation/live-$pace.log
  while ! { [[ -f $log ]] && grep -q '^exit 0$' $log }; do
    wait_for_screen "the checked $pace run"
    MTL_DEBUG_LAYER=1 MTL_DEBUG_LAYER_WARNING_MODE=nslog MTL_DEBUG_LAYER_ERROR_MODE=nslog \
      MTL_SHADER_VALIDATION=1 MTL_SHADER_VALIDATION_REPORT_TO_STDERR=1 \
      "$lock" --exclusive --wait 3600 -- $app run --out $root/validation/live-$pace.csv --pace $pace \
      --seconds 4 --warmup 2 --idle $idle > $log 2>&1
    code=$?
    for need in API GPU; do
      (( code != 0 )) || grep -q "Metal $need Validation Enabled" $log || { print "Metal's $need checks were not on" >> $log; code=1 }
    done
    if (( code == 0 || code == 4 )) && grep -Evq "$known" $log; then
      print "the log holds a line that is not known to be harmless" >> $log
      code=1
    fi
    print "exit $code" >> $log
    cat $log
    (( code == 0 || code == 3 || code == 4 )) || { print "STOPPED: the checked $pace run ended with code $code"; exit $code }
    (( code == 4 )) && may_fail_again
  done
done
for (( r = 1; r <= rounds; r++ )); do
  for m in $modes; do
    p=(${=m})
    name=r$r-${p[1]}-${${p[2]/yes/direct}/no/composited}-${p[3]}-${p[4]}
    out=$root/runs/$name.csv
    while ! { [[ -f $out ]] && grep -q '^# valid=yes$' $out }; do
      wait_for_screen $name
      print "== $name  $(date '+%H:%M:%S')  load $(sysctl -n vm.loadavg)"
      ps -axo pcpu,comm -r | sed -n '2,6p' > $root/runs/$name.busy.txt
      "$lock" --exclusive --wait 3600 -- $app run --out $out --window $p[1] --opaque $p[2] --pace $p[3] \
        --drawables $p[4] --seconds $seconds --idle $idle 2>&1
      code=$?
      # 3 = the player came back before it began, 4 = the run does not count: both are tried again.
      (( code == 0 || code == 3 || code == 4 )) || { print "STOPPED: $name ended with code $code"; exit $code }
      (( code == 4 )) && { mv $out $root/runs/$name.unusable-$(date +%H%M%S).txt; may_fail_again }
    done
  done
done
print "all runs done"
