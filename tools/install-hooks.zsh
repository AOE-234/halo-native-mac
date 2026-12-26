#!/bin/zsh
# Puts .githooks/{pre-commit,pre-push,commit-msg} in force for the repository and all its worktrees, by copying them into
# the common .git/hooks. Nothing happens until this is run; run it again after changing a hook.
# usage: tools/install-hooks.zsh [REPOSITORY]
set -eu -o pipefail
source_dir=${0:A:h:h}/.githooks
repo=${1:-${0:A:h:h}}
[[ -z $(git -C $repo config --get core.hooksPath || true) ]] ||
  { print -u2 "STOPPED: core.hooksPath is set, so .git/hooks is not used. Nothing was changed."; exit 1 }
hooks=$(git -C $repo rev-parse --path-format=absolute --git-common-dir)/hooks
mkdir -p $hooks
names=(pre-commit pre-push commit-msg)
# Somebody else's hook is not written over.
for name in $names; do
  [[ ! -e $hooks/$name ]] || cmp -s $source_dir/$name $hooks/$name || grep -q 'AGENTS.md' $hooks/$name ||
    { print -u2 "STOPPED: $hooks/$name is there already and is not ours. Nothing was changed."; exit 1 }
done
for name in $names; do
  cp $source_dir/$name $hooks/$name
  chmod +x $hooks/$name
done
print "installed in $hooks: $names"
