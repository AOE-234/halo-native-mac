#!/bin/zsh
# usage: record.sh OUT_DIR JOB1_BUILD   (run under build-lock.zsh --exclusive; about 2 minutes)
B=$1; J=$2; here=${0:A:h}; mkdir -p $B/results/record $B/logs; rm -f $B/results/record/round-*.csv(N)
uptime
$B/bin/order_ops > $B/logs/order-ops.log; echo "order_ops exit $?"
for r in {1..8}; do $B/bin/guest_bench $J/bench/cases.bin $B/results/record/round-$r.csv 60 || exit 1; done
$B/bin/guest_memory > $B/logs/guest-memory.log; echo "guest_memory exit $?"
$B/bin/guest_order_test 1500 > $B/logs/guest-order.log; echo "guest_order_test exit $?"
uptime
python3 -I $here/summary.py $B/results/record $J/results > $B/logs/summary.txt; echo "summary exit $?"
