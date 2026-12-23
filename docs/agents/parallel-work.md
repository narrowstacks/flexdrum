# Parallel agents: claims and one-system checks

Several agents often work at once in separate worktrees. Two failure modes cost the most:
stepping on each other's files, and building two systems for one job (two export paths, two
name reservers, two free-space checks). The architecture review (#229 to #237) found both.

## Claims file

`~/workspace/flexdrum-wt/CLAIMS.md` (outside the repo) lists each running agent: issue, branch,
the new modules, types, settings, helpers or platform functions it adds, and the shared files it
edits.

- At start: read it, then add your entry.
- When you add a new module, type, setting, helper or platform function: update your entry.
- When your PR merges or closes: delete your entry.

Cloud sessions can't see this file: the open PRs are the claims there, so open yours as a draft
early.

## Before you build something new

1. Search main: `rg` for the job, not just the name (for example "free space", "reserve name").
2. Search open PRs: `gh pr list`, then `gh pr diff <n>` for likely ones. In a cloud session:
   `gh api 'repos/{owner}/{repo}/pulls?state=open'`, then `.../pulls/<n>/files`.
3. Read `CLAIMS.md`, on a computer.

If an equivalent exists or is planned, reuse or extend it. If it is in another agent's unmerged
branch, tell the coordinator instead of building a second one; the coordinator decides who owns
it and may stack your branch on theirs. A claim is a reason to look, not a veto: if it is stale or
does a different job, say so and carry on.

## Coordinator

- Put the other running agents' claims in each new agent's brief.
- Do not run two agents on the same subsystem at once; stack or queue them.
- Before landing a group, list the new public items across its PRs
  (`git diff origin/main...<branch> | rg '^\+\s*pub (fn|struct|enum|mod|trait)'`) and look for
  pairs that do the same job; merge them before landing.
