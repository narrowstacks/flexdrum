#!/bin/sh
# Fail if a text file git sees (tracked, or untracked and not ignored) has an em dash (U+2014).
# The house style never uses it in code, comments or docs.
cd "$(dirname "$0")/.." || exit 1
git grep --untracked -nI -e "$(printf '\342\200\224')"
case $? in
    0) echo "Em dash found above: use a comma, colon, parentheses or a period." >&2; exit 1 ;;
    1) exit 0 ;;
    *) exit 1 ;; # git itself failed, which must not pass as clean
esac
