# Screenshots in PRs and issues

A reviewer judges a visual change by looking at it, not by reading the diff. So:

- **PRs**: a PR that changes what the app looks like (layout, color, spacing, icons, text a person
  sees, a new or changed control, sheet, panel or window) shows it in the PR body. Give a before
  and an after for a change to something that exists, and an after for something new. Show each
  state the change touches (empty, hover, error, light and dark theme where they differ). A PR
  with no visible change needs nothing.
- **Issues**: an issue that reports a visual bug, or proposes a visual change, has a screenshot of
  what it looks like now. A proposal also shows the idea where it can: a mockup, a sketch, or a
  screenshot of a prototype branch.

If you cannot make a screenshot (for example, the bug needs the scanner, or only shows on one OS),
say so in the PR or issue, say why, and describe what a person sees instead.

## Making screenshots

Use the offscreen UI harness (`just ui-test`, which runs `tools/ui-test.sh`; commands in
`crates/flexdrum/src/bin/flexdrum-uitest.rs`). It opens the real window without a display, so it
works in a cloud container too:

```sh
cat > /tmp/shot.txt <<'S'
# open the state you changed, then:
shot my-change-after.png
S
just ui-test /tmp/shot.txt --size 1440x900
```

`shot` writes under `out/ui-shots/` (git-ignored). For a before image, run the same script on
`origin/main` in a second worktree. On Linux the harness needs a headless GPU: see the cloud setup
in `docs/perf/` (`apt-get install libxkbcommon-dev libxkbcommon-x11-dev mesa-vulkan-drivers`).

Crop to the part that changed when the whole window adds nothing, and keep the full window when
the place on screen matters.

## Putting them in the PR or issue

- **In the browser**: drag the image into the GitHub text box.
- **From the command line or a local agent**: `gh --attach` (gh 2.99 or later) uploads the images
  and rewrites `![alt](./after.png)` in the body to the uploaded URL. The `github-attach` skill
  (`.claude/skills/github-attach/SKILL.md`) has the commands. Uploads cannot be deleted, so check
  first before you upload anything sensitive.
- **From a Claude Code cloud session**: `gh pr` and `gh issue` don't work there (GitHub's GraphQL
  API is blocked), so `--attach` is not available. Push the images to the `screenshots` branch and
  link the raw file instead. That branch holds only images and never merges.

```sh
git worktree add --detach /tmp/shots && cd /tmp/shots
if git fetch origin screenshots; then git checkout -B screenshots FETCH_HEAD
else git checkout --orphan screenshots && git rm -rqf .; fi   # first use only
mkdir -p <your-branch-name> && cp <repo>/out/ui-shots/*.png <your-branch-name>/
git add -A && git commit -m "screenshots: <your-branch-name>"
git push origin screenshots
```

Then in the PR or issue body:

```md
| Before | After |
| --- | --- |
| ![Export sheet before](https://raw.githubusercontent.com/narrowstacks/flexdrum/screenshots/<your-branch-name>/before.png) | ![Export sheet after](https://raw.githubusercontent.com/narrowstacks/flexdrum/screenshots/<your-branch-name>/after.png) |
```

Give each image alt text that says what it shows. If the push to `screenshots` is refused, attach
the images to your reply to the person instead and say in the PR that they are there.

Never commit screenshots to your PR branch: they would end up in `main`.
