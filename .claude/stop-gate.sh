#!/usr/bin/env bash
# Stop hook: block "done" while the gate is red. stop_hook_active guards against loops.
grep -q '"stop_hook_active": *true' && exit 0
cd "$(dirname "$0")/.." || exit 0
out=$(make check 2>&1) && exit 0
printf 'make check is red; fix before finishing:\n%s\n' "$(tail -40 <<<"$out")" >&2
exit 2
