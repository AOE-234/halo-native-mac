#!/bin/zsh
# Quick type and lint check of the host crate: one job, low priority, no link step.
here=${0:A:h}; exec nice -n 15 "$here/build-host.sh" clippy
