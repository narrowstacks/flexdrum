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
`origin/main` in a second worktree. On Linux the harness needs a Vulkan driver, and
Mesa's software one will do: `just linux-deps`, then `apt-get install -y mesa-vulkan-drivers`.

Crop to the part that changed when the whole window adds nothing, and keep the full window when
the place on screen matters.

## Putting them in the PR or issue

Use the `uploading-attachments` skill (`.claude/skills/uploading-attachments/SKILL.md`): `gh
--attach` on a computer, and the `screenshots` branch in a cloud session. In the browser, drag the
image into the GitHub text box.

Put a before and an after side by side:

```md
| Before | After |
| --- | --- |
| ![Export sheet before](before-url) | ![Export sheet after](after-url) |
```

Give each image alt text that says what it shows.
