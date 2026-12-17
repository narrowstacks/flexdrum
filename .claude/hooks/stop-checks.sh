#!/bin/sh
# Claude Code Stop hook: before a cloud session may finish, run the fast checks on what it
# changed (tools/check-changed.sh: rustfmt, clippy on the changed crates, UI text, justfile).
# On a failure Claude gets the output and goes back to fix it (exit 2). After three failed tries
# in a row it may stop, with a note, and CI has the last word.
#
# Runs only in cloud sessions (CLAUDE_CODE_REMOTE=true), because hooks run outside the sandbox.
# FLEXDRUM_STOP_CHECKS=1 turns it on elsewhere, FLEXDRUM_STOP_CHECKS=0 turns it off.
input=$(cat)

case "${FLEXDRUM_STOP_CHECKS:-}" in
    0) exit 0 ;;
    1) ;;
    *) [ "${CLAUDE_CODE_REMOTE:-}" = true ] || exit 0 ;;
esac

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
git rev-parse --git-dir >/dev/null 2>&1 || exit 0

# State per worktree, outside the tree: the last state that passed, and the tries this session.
state="$(git rev-parse --absolute-git-dir)/flexdrum-stop-checks"
mkdir -p "$state"
session=$(printf '%s' "$input" | sed -n 's/.*"session_id" *: *"\([^"]*\)".*/\1/p' | tr -cd 'A-Za-z0-9_-')
tries="$state/tries-${session:-none}"

# Skip the run when nothing changed since the last pass (Claude often stops several times).
key=$({
    git rev-parse HEAD
    git diff HEAD
    git ls-files --others --exclude-standard | while IFS= read -r f; do
        printf '%s ' "$f"
        git hash-object "$f" 2>/dev/null
    done
} | git hash-object --stdin)
[ "$(cat "$state/passed" 2>/dev/null)" = "$key" ] && exit 0

log="$state/last.log"
if tools/check-changed.sh >"$log" 2>&1 </dev/null; then
    echo "$key" >"$state/passed"
    rm -f "$tries"
    exit 0
fi

echo try >>"$tries"
if [ "$(wc -l <"$tries")" -gt 3 ]; then
    rm -f "$tries"
    echo '{"systemMessage": "The fast checks (tools/check-changed.sh) still fail after three tries. CI will show the failure."}'
    exit 0
fi

{
    echo "The fast checks failed on the files you changed (tools/check-changed.sh). Fix them, then finish."
    echo "Full log: $log"
    tail -n 80 "$log" | tail -c 8000
    echo "If a check is wrong or you cannot reach something it needs, do not work around it or weaken the check. Say what blocks you."
} >&2
echo "Checks failed"
exit 2
