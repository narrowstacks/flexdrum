---
name: verify
description: Prove a Flexdrum change works before committing or opening a PR - run the checks it needs, use the app or flexctl with the simulator, look at what changed. Use before every commit and PR that changes code, and whenever asked to check, verify or confirm a change.
---

# Verify a change

Run the steps that apply to the change, once each, and show their output in your reply: Aaron was
not there to see it. A docs-only change needs only `just check-em-dash`, plus the help tests for a
file in `docs/help/`.

A cloud session needs the build packages first: `pip install rust-just`, then `just linux-deps`,
then `apt-get install -y mesa-vulkan-drivers` for the offscreen window.

## 1. Run the checks the change needs

| The change touches | Run |
| --- | --- |
| anything | `just check` |
| a crate | `just test -p <crate>` |
| `platform/`, or imaging's `host/` | `just check-platform` |
| text a person sees, or `docs/help/` | `just ui-text`, `just test -p flexdrum --lib help` |
| shortcuts or Settings | the generated help topics (`docs/agents/help.md`) |
| the app window | the `tests/ui` scripts for that area: `just ui-test tests/ui/<name>.txt` |

## 2. Use it

- **App**: write a short UI script that goes through the changed part and takes a `shot` of each
  state it touches, run it with `just ui-test <script>`, then open the images and look at them.
  `docs/agents/screenshots.md` has an example, and the commands are documented in
  `crates/flexdrum/src/bin/flexdrum-uitest.rs`.
- **Scanning or `flexctl`**: use the simulator, for example
  `just flexctl scan --sim -o /tmp/scan.fff`, then read the file back with `flexctl`.
- Try one thing that should fail or be refused, such as a bad value, a full disk or a cancelled
  scan.

## 3. Check the frame time

Only for a change to what runs on each frame: `just bench <script>` once on `origin/main` and once
on the branch. Main-thread time stays at or under 6 ms a frame. The software driver of a cloud
session is not a fair measure, so leave this to a computer with a GPU and say so.

## 4. Report

Show the commands you ran and their results, what you saw in the images, and anything you couldn't
check and why. Name what still needs a real scanner. For a visual change, put the images in the PR
body with the `uploading-attachments` skill.
