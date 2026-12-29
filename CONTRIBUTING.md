# Contributing to Flexdrum

## Before you start

Open an issue before you start a large feature or a change to what Flexdrum is for, so we can agree
on the scope before you write the code. A small fix can go straight to a pull request.

## Pull requests

- Send independent changes as separate pull requests against `main`.
- Group small commits that only make sense together into one pull request.
- Say what you tested, and what still needs a real scanner.
- Run `just check` and the tests for the crates you changed (`just test -p <crate>`).

## Changes that depend on each other

GitHub cannot use a branch in your fork as the base of a pull request here, so a pull request for a
later change also shows every change before it. To keep each one easy to review:

1. Open a pull request for the first change only.
2. Keep the later changes on branches in your fork, and link them from the issue so we can see where
   the work is going.
3. Open the next pull request when the first one is merged.

If you have two independent series, you can have one pull request open for each. We land a series
with merge commits, so your later branches normally do not need a rebase.
