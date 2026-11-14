#!/bin/sh
# Installs the repository-managed hook into the common Git directory so every
# linked worktree runs the same pre-commit policy.
set -eu

repo_root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
common_dir=$(git -C "$repo_root" rev-parse --git-common-dir)
case "$common_dir" in
    /*) ;;
    *) common_dir="$repo_root/$common_dir" ;;
esac

mkdir -p "$common_dir/hooks"
install -m 755 "$repo_root/.githooks/pre-commit" "$common_dir/hooks/pre-commit"
echo "Installed pre-commit hook at $common_dir/hooks/pre-commit"
