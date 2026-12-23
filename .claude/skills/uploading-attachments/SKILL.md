---
name: uploading-attachments
description: Attach screenshots, GIFs or videos to a GitHub PR, issue or comment, from a computer or a cloud session. Use when a PR or issue needs images, such as the before and after shots that visual changes require.
---

# Uploading attachments

Get the files at `$ARGUMENTS` (PNG, JPEG, GIF, WebP or video) into a GitHub PR or issue without
committing them to the PR branch, where they would end up in `main`. If no paths were given, use
the images you just made for the change.

GitHub can't delete an uploaded file, so ask before you upload anything private.

## On a computer

`gh` uploads with its `--attach` flag, up to 50 files a call. `gh pr edit --help | grep -- --attach`
shows whether this `gh` has it; if not, it needs an update.

| Target | Command |
| --- | --- |
| New PR or issue | `gh pr create --body-file body.md --attach ...` (or `gh issue create`) |
| Existing PR body | `gh pr edit <n> --attach ...` (appends to the body) |
| Comment | `gh pr comment <n> --body-file body.md --attach ...` (or `gh issue comment`) |

- Repeat `--attach` for each file, with alt text after `#`: `--attach './login.png#The error state'`.
- To place an image in the text, such as a before and after table, write `![alt](./before.png)` in
  the body and pass the same file with `--attach`. gh swaps in the uploaded URL. Paths in a
  `--body-file` are relative to its folder, then the working directory.

## In a cloud session

`gh pr` and `gh issue` don't work there (GitHub's GraphQL API is blocked), so neither does
`--attach`.

- **Public repo**: push the images to the `screenshots` branch, which holds only images and never
  merges, and link the raw files.

  ```sh
  git worktree add --detach /tmp/shots && cd /tmp/shots
  if git fetch origin screenshots; then git checkout -B screenshots FETCH_HEAD
  else git checkout --orphan screenshots && git rm -rqf .; fi   # first use only
  mkdir -p <branch> && cp <images> <branch>/
  git add -A && git commit -m "screenshots: <branch>" && git push origin screenshots
  ```

  Link each one as
  `![What it shows](https://raw.githubusercontent.com/narrowstacks/<repo>/screenshots/<branch>/after.png)`.
- **Private repo, or the push is refused**: raw links need a sign-in there, so attach the images to
  your reply to Aaron and say in the PR that they are there.

## Check it worked

Read the posted body back (`gh api repos/narrowstacks/<repo>/pulls/<n> --jq .body`) and look for the
image URLs. A `./` path still in the body means the upload failed.
