# Reviewing a Flexdrum pull request

Review in a fresh session, not the one that wrote the change: the author already believes it
works.

## What to report

Every finding names a file and a line as evidence, and says what goes wrong: the input, and the
wrong output. A finding you can't tie to a line is a question, so ask it as one. If a bug is part
of a pattern, say so, so every case gets fixed.

The worst failures here lose or silently change a scan, or send a scanner a command it should not
get. Those are always Important. So are these:

- A 3F, TIFF or DNG written differently from what FlexColor or the round-trip tests expect, or an
  export that skips the shared path that links, records and verifies.
- A second system for a job that already has one (export, naming, develop, render, free space).
- A `target_os` check outside `platform/`, or a platform function missing on one OS.
- Develop, render, histogram, thumbnail or texture work on the main thread, or `cx.notify()` on
  `Workspace` for a viewer-only change.
- Display text that is saved, compared or matched on, or user-visible text outside the Fluent file.
- A claim of hardware support, or that something works on a scanner, that nobody tested.
- A change a person sees with no changelog line, help topic or screenshot
  ("Pull requests and issues" in `CLAUDE.md`).

## What to skip

`Cargo.lock`, the generated help topics (`shortcuts.md`, `settings-*.md`), and anything CI already
checks, such as formatting and clippy.

## Nits

Style and naming are a Nit. Report five of those at most, and don't fix them yourself: each fix
starts another review round.

## One round

Report everything you found in one review. If a later round finds nothing new above Nit, say the
PR is ready.
