# Writing help topics

The help topics in `docs/help/` are the user docs for the app and the website. The app embeds
them (`crates/flexdrum/src/help.rs`, through `build.rs`) and shows them in the help panel; the
app's Website workflow copies the folder into the site, which shows each topic at
`https://flexdrum.narrowstacks.dev/docs/<topic id>`. One file serves both, so write for both.

## A topic file

`docs/help/<id>.md`. The file name is the topic id and the website slug: keep it stable, because
links and F1 depend on it.

```markdown
---
title: Pair a network scanner
description: Connect to a scanner on another computer with a pairing code.
section: network
order: 20
platforms: macos, linux
elements: network-pair-sheet, toolbar-network
---
Body text.
```

- `title` and `section` are required. `section` is an id from `docs/help/sections.txt`, which
  holds the section titles in display order (`id = Title`). The website sidebar uses the same
  groups.
- `order` sorts topics inside a section (lowest first).
- `description` is one sentence for search results and link previews.
- `platforms` limits the topic to some systems in the app (the website shows all topics). Leave
  it out for topics that apply everywhere.
- `web-only: true` keeps the topic out of the app (its panel and search), for pages that only
  help before the app is installed, such as the install guides. A link to it in the app opens
  its website page. A web-only topic cannot claim `elements`.
- `elements` are UI test ids (`tid`) that the topic explains. F1 over one of them opens the
  topic. An id can belong to one topic only.
- Header values are one line each, with no quotes.

## The body

The app and the website both read a topic as Markdown (CommonMark with GitHub's tables,
strikethrough and bare links).

- `##` headings for the parts of a topic and `###` for the parts of a part. The title in the
  header is the top heading, so do not start with `#`.
- Paragraphs, `- ` bullets and `1. ` numbered steps. To nest a list, indent it to the text of the
  item above it.
- Inline `**bold**` for the names of controls, `` `code` `` for commands, file names and typed
  text, `*italic*`, `~~strikethrough~~` and `[label](target)` links.
- Code blocks between ```` ``` ```` lines for commands to copy (each one has a copy button in the
  app), `> ` quotes, and `---` for a line between parts.
- Tables, kept to two or three short columns, because the help panel is 300 pixels wide.
- Link targets: `help:<topic id>` for another topic, `https://...` for a web page. A line that is
  only a link shows as a button.
- `![alt text](img/name.webp)` on its own line for a picture from `docs/help/img/`. Always give
  alt text. Make pictures with the UI harness (`just ui-test`, `shot`) or from a real
  scanner session, crop them to what the topic talks about, and save them as WebP. All pictures
  together must stay under 3 MB (a test checks this).
- No HTML, footnotes, check boxes or `[label][name]` links: the app cannot show them, and a test
  fails on them.

## Rules

- Text follows `docs/style/ui-text.md` (STE). `cargo test -p flexdrum --lib i18n` checks every
  topic, title, description and section title. Never use the em dash.
- Name controls with the words the app shows, in bold: **Settings > Connect**.
- Say what is tested and what is not. Only the 848 and the Photo are tested with real
  hardware.
- A PR that changes what a person sees or does updates the topic that describes it.
- `cargo test -p flexdrum --lib help` checks that links, sections, pictures and elements resolve.

## Generated topics

`shortcuts.md` and the `settings-*.md` topics are made from the code
(`crates/flexdrum/src/workspace/help_topics.rs`): the shipped shortcuts, and the Settings search
index with each row's info card. Do not edit them by hand. After a change to the shortcuts or to
Settings, run `FLEXDRUM_WRITE_HELP=1 cargo test -p flexdrum --lib help_topics` and commit the
changed files; the same test fails in CI when they are out of date.

## More in Help

An inspector section's info card links to the topic that claims `section-<title>` in its
`elements` (for example `section-conversion`). A Settings row's info card links to its pane's
`settings-*` topic.
