#!/bin/sh
# Claude Code Stop hook. When Claude ends a turn in a cloud session, run the fast checks on what
# the branch changed (check-changed.sh, also `just check-changed`). Exit 2 sends Claude back with
# the output; after three failures in a row it may stop with a note, and CI has the last word.
# Any other exit code reads as a broken hook, not a failed check.
#
# Cloud only by default, because hooks run outside the sandbox. CLAUDE_STOP_CHECKS=1 turns it on
# for your own machine, CLAUDE_STOP_CHECKS=0 turns it off everywhere.
#
# Deep Field, Flexdrum and Hedgerows share this file. Change it in all three; what each repo
# checks lives in its own check-changed.sh.
input=$(cat)

case "${CLAUDE_STOP_CHECKS:-}" in
    0) exit 0 ;;
    1) ;;
    *) [ "${CLAUDE_CODE_REMOTE:-}" = true ] || exit 0 ;;
esac

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
git rev-parse --git-dir >/dev/null 2>&1 || exit 0

check=scripts/check-changed.sh
[ -f "$check" ] || check=tools/check-changed.sh

# State per worktree, outside the tree: the last state that passed, and the tries this session.
state="$(git rev-parse --absolute-git-dir)/claude-stop-checks"
mkdir -p "$state"
session=$(printf '%s' "$input" | sed -n 's/.*"session_id" *: *"\([^"]*\)".*/\1/p' | tr -cd 'A-Za-z0-9_-')
tries="$state/tries-${session:-none}"

# A state that already passed is not checked again (Claude often stops several times).
key=$({
    git rev-parse HEAD
    git diff HEAD
    git ls-files --others --exclude-standard | while IFS= read -r f; do
        printf '%s ' "$f"
        git hash-object "$f" 2>/dev/null
    done
} | git hash-object --stdin)
if [ "$(cat "$state/passed" 2>/dev/null)" = "$key" ]; then
    echo "Already checked."
    exit 0
fi

log="$state/last.log"
if "$check" >"$log" 2>&1 </dev/null; then
    echo "$key" >"$state/passed"
    rm -f "$tries"
    echo "Checks passed."
    exit 0
fi

echo try >>"$tries"
if [ "$(wc -l <"$tries")" -gt 3 ]; then
    rm -f "$tries"
    echo "{\"systemMessage\": \"$check still fails after three tries. Report what blocks it; CI will show the failure.\"}"
    exit 0
fi

{
    echo "$check failed on what this branch changed. Fix it, then finish. Full log: $log"
    tail -n 80 "$log" | tail -c 8000
    echo "If a check is wrong, or needs something you cannot reach, say what blocks you. Do not work around it or weaken it."
} >&2
# Keep this line: a hook with no stdout can look like a missing script to Claude Code.
echo "Checks failed."
exit 2
