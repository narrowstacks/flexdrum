---
name: github-attach
description: Attach screenshots or videos to a GitHub PR, issue or comment with gh's --attach flag. Use whenever a PR or issue needs images, such as the before and after shots that visual changes require.
---

# Uploading attachments

Attach the files at `$ARGUMENTS` to a GitHub PR or issue with the GitHub CLI's built-in
`--attach` flag (gh 2.99 or later). No browser, cookies or scripts are needed.

**Heads up:** Uploaded assets **cannot be deleted** from GitHub's CDN. Check with the user
before uploading sensitive screenshots.

## Workflow

1. If `$ARGUMENTS` is empty, ask for one or more file paths. Use PNG, JPEG, GIF, WebP or video files.
2. Run `gh --version` and `gh auth status`. If gh is older than 2.99, ask the user to update it.
   If auth fails, tell the user to run `gh auth login`.
3. Attach the files with one of these commands (up to 50 files each; repeat `--attach`):

   | Target | Command |
   |--------|---------|
   | New PR | `gh pr create --body-file body.md --attach ...` |
   | PR comment | `gh pr comment <n> --body-file body.md --attach ...` |
   | Existing PR body | `gh pr edit <n> --attach ...` (appends to the body) |
   | New issue | `gh issue create --body-file body.md --attach ...` |
   | Issue comment | `gh issue comment <n> --body-file body.md --attach ...` |

4. Put alt text after `#`: `--attach './login.png#The login error state'`.
5. To place an image in the text (for example a before/after table), reference it in the
   body as `![alt](./before.png)` and pass the same file with `--attach`. gh rewrites the
   reference to the uploaded URL. Paths in a `--body-file` are relative to its directory,
   then the working directory. Attached files the body does not reference are appended
   (for `gh pr edit`, appended to the existing body).
6. Confirm the upload. Read the posted body back and look for the asset URLs:
   `gh pr view <n> --json body --jq .body` (or `gh issue view <n> --comments`). Each image
   should be a `https://github.com/user-attachments/assets/...` link. A `./file` path that is
   still in the text means gh did not match it to an `--attach` file: fix the path and run
   `gh pr edit <n> --body-file body.md --attach ...` again. Then give the user the PR or
   issue link.

## Cloud sessions

Claude Code cloud sessions cannot run `gh pr` or `gh issue` (GitHub's GraphQL API is blocked
there), so `--attach` does not work. Use the `screenshots` branch in
`docs/agents/screenshots.md` instead.
