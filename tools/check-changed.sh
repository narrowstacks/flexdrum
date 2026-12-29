#!/bin/sh
# The fast part of `just check`, for the files this branch changed: em dashes, rustfmt and clippy
# on the changed crates, the UI text checks when the app crate or its Fluent messages changed, and
# the justfile format when the justfile changed. "Changed" means committed since this branch left
# origin/main, staged, unstaged or untracked. CI still runs the whole workspace; this only
# catches the common slips before a push. The Claude Code Stop hook (.claude/hooks/on-stop.sh)
# runs it before a cloud session may finish.
#
# Prints nothing and exits 0 when nothing it checks changed.
set -u

cd "$(dirname "$0")/.." || exit 1

# A cloud checkout's origin/main can be days old, which would count main's own commits as changed.
limit=""
command -v timeout >/dev/null 2>&1 && limit="timeout 20"
$limit git fetch -q origin main 2>/dev/null || true
base=$(git merge-base HEAD origin/main 2>/dev/null || git rev-parse HEAD)
changed=$({
    git diff --name-only "$base"
    git diff --name-only --cached
    git ls-files --others --exclude-standard
} | sort -u)
[ -n "$changed" ] || exit 0

# Crates whose files changed; the whole workspace when the root manifest or lock file changed.
crates=""
workspace=false
for f in $changed; do
    case "$f" in
        Cargo.toml | Cargo.lock | rust-toolchain* | clippy.toml | rustfmt.toml | .cargo/*)
            workspace=true
            ;;
        crates/*/*)
            dir=${f#crates/}
            dir=${dir%%/*}
            [ -f "crates/$dir/Cargo.toml" ] || continue
            case " $crates " in *" $dir "*) ;; *) crates="$crates $dir" ;; esac
            ;;
    esac
done

failed=""
run() {
    name=$1
    shift
    echo "== $name: $*"
    if ! "$@"; then
        failed="$failed $name"
    fi
}

run em-dash tools/check-em-dash.sh

packages=""
for c in $crates; do
    p=$(sed -n 's/^name = "\(.*\)"/\1/p' "crates/$c/Cargo.toml" | head -1)
    packages="$packages -p $p"
done

if $workspace; then
    run fmt cargo fmt --check
    run clippy cargo clippy --workspace --all-targets -- -D warnings
elif [ -n "$packages" ]; then
    # shellcheck disable=SC2086 # one -p per package
    run fmt cargo fmt --check $packages
    # shellcheck disable=SC2086
    run clippy cargo clippy $packages --all-targets -- -D warnings
fi

if $workspace || echo "$changed" | grep -q '^crates/flexdrum/'; then
    run ui-text cargo test -q -p flexdrum --lib i18n
fi

if echo "$changed" | grep -qx 'justfile'; then
    if command -v just >/dev/null 2>&1; then
        run justfile sh -c 'just --fmt --check && just --list >/dev/null'
    else
        echo "== justfile: skipped, just is not installed (CI checks it)"
    fi
fi

if [ -n "$failed" ]; then
    echo "FAILED:$failed"
    exit 1
fi
