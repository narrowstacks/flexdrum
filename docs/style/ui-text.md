# UI text style (ASD-STE100)

Every English text a person reads in Flexdrum follows this guide: labels, tooltips, info cards,
notes, status lines, errors, notifications, sheets and the help pages in `docs/help/`. The rules
come from ASD-STE100 Simplified Technical English (Issue 9). This page is our own short summary
and our own word list. It does not copy the STE dictionary, which is copyright ASD and free to
request from <https://asd-ste100.org/>. We use STE as a strict guide; we do not claim formal STE
compliance. Plan and decisions: issue #483.

`cargo test -p flexdrum --lib i18n` checks the rules that a program can check (see
[Checks](#checks)). The other rules are for the writer and the reviewer.

## Why

Short, plain sentences are easier to read on a busy screen, and easier to translate (#479). One
word for one meaning lets a person learn the app once: "select" always means the same thing.

## Where text goes

| Kind | Length | Shown | Use for |
| --- | --- | --- | --- |
| Label | 1 to 4 words. Title Case for menu items, buttons and sheet titles. Sentence case for settings, fields and switches | Always | What the control is |
| Inline note | One sentence, at most 12 words | Always | Only to prevent data loss, hardware damage or a failed scan |
| Tooltip | 1 or 2 sentences, at most 25 words | On hover | What the control does, for a control whose name is not enough |
| Info card | At most 6 sentences, plus an optional "More in Help" link | Opened from the ⓘ button next to the label | How it works, numbers, recommendations, FlexColor comparisons |
| Help page | Any length, STE sentences | Help panel | Procedures and background |
| Status line | One sentence, or a short phrase with a value | Status bar | What happened, or what to do next |

- Tooltips open on hover only (GPUI has no focus tooltips), so a keyboard user cannot read
  them. Text that a person needs, and text that prevents a mistake, goes inline or in an info
  card, never in a tooltip only. The info card opens with a click, or with Enter or Space.
- The ⓘ button is a control that gets focus, with the accessible name "About *label*".
- A Fluent message holds the label as its value and the other text as attributes:

  ```ftl
  prefs-scanning-check-holder = Check the holder before each batch scan
      .tooltip = Flexdrum reads the holder before each job. If the holder changed, the batch stops.
  prefs-scanner-clean-every = Clean every
      .info = Imacon recommends service after 25,000 scans or 12 months. …
  ```

- A comparison with FlexColor goes in an info card or in `docs/flexcolor-feature-parity.md`, not
  in a label, a note or a tooltip.

## Status marks

A result, a warning or an error has a small icon in the color of its state, before the text. Use
`widgets::status_line` (or `status_caption` in a narrow panel), and `tell_done`, `tell_warning` and
`tell_failed` for the status bar.

| State | Mark | Use for |
| --- | --- | --- |
| `Ok` | Green check | A job that the person waited for is complete, or something is installed or connected |
| `Warn` | Amber triangle | The person must look at something, or an action did not start |
| `Error` | Red cross | Something failed |
| `Busy`, `Off` | Gray | It runs now, or it is not set up |

- The text says the state without the color: "Installed", not only a green dot. Some people do not
  see the color.
- The text stays in the normal text color. Only the icon has the color.
- Routine feedback ("Undone", "Path copied") has no mark. If all messages are green, green says
  nothing.
- Green is a promise. If a check left something out, use `Warn` or `Off`.

## Sentence rules

1. **Length.** An instruction has at most 20 words. A description has at most 25 words. A
   paragraph (an info card, a help paragraph) has at most 6 sentences.
2. **One instruction in one sentence.** Two actions that occur at the same time can share a
   sentence: "Hold Shift and click."
3. **Imperative for instructions.** "Put the holder in the scanner." Not "The holder should be
   put in the scanner" and not "You will want to put…".
4. **Condition first.** "If the holder changed, the batch stops." Not "The batch stops if…".
5. **Active voice, subject first.** "Flexdrum reads the holder." Use the passive only in a
   description when the agent is not known or not important ("Errors are always kept" is
   acceptable, "The log always keeps errors" is better).
6. **Present tense** for what the app does. "The scan stops." Not "The scan will stop."
7. **No -ing forms**, except in technical names ("Unsharp masking" is not ours; "Scanning" as a
   progress label is a technical name, see below). Write "Flexdrum reads the holder", not "Reading
   the holder is…".
8. **Noun clusters** have at most 3 words. "Holder code strip" is acceptable. "Scanner holder code
   strip reader" is not: write "the reader for the code strip on the holder".
9. **Articles.** Keep "the", "a" and "an" in sentences. Labels can drop them.
10. **No contractions, idioms or phrasal verbs.** "Cannot", not "can't". "Remove", not "take
    off". "Start", not "kick off". Exception: "turn on" and "turn off" for switches (see the
    word list).
11. **No semicolons.** Write two sentences. A colon is acceptable before a value or a list.
12. **Warnings and cautions** give the command first, then the reason: "Do not disconnect the
    scanner during a scan. The scan stops and the frame is lost."
13. **Pronouns.** Do not use "it", "this" or "they" when the reader cannot see at once what the
    word refers to. Repeat the noun.
14. **Plurals** come from a Fluent select on the number (`{ $count -> [one] … *[other] … }`),
    never from "(s)".

## Labels

Labels follow the word list, but not the sentence rules. They say what the control is, not how it
works. A label is a noun phrase ("Batch fit", "Scan memory") or a short command ("Export",
"Mark cleaned"). A switch label says what is true when the switch is on ("Detect frames after
each preview").

Progress labels and status phrases that end in "..." ("Scanning...", "Exporting 3 of 5...") use
the -ing form as a technical name. Keep them short.

## Word list

One approved word for one meaning. The middle column is the word to use; the right column lists
the words that it replaces. `GLOSSARY.md` is the source for domain terms, and its terms are
technical names here.

| Meaning | Use | Do not use |
| --- | --- | --- |
| Make a choice from items or options | select | pick, choose |
| Use the mouse or trackpad button | click | tap, hit |
| Use a key, or a button on the scanner | press | hit, type (for one key) |
| Put text in a field | type | enter (for text), input |
| Come into view | show | appear, display (verb) |
| Go out of view | close, hide | disappear, dismiss |
| Put a holder into the scanner | put … in | insert, load |
| Take a holder out of the scanner | remove | take out, pull |
| Take an item out of a list or a document | remove | take off, drop |
| Delete a file or a preset for good | delete | erase, wipe, discard (except "Close Without Saving") |
| Make a switch on or off | turn on, turn off | enable, disable, switch on, toggle |
| Begin an action | start | begin, commence, kick off, initiate |
| End an action before it is complete | stop, cancel | abort, halt, kill |
| Do again | again, do … again | re-, redo (except the Redo command) |
| Not done by the app | manually | by hand, by yourself |
| Can do | can | may, is able to |
| Is possibly true | possibly | may, might |
| Recommendation | we recommend, Imacon recommends | should, ought to |
| Before an example | for example | e.g., such as (in a sentence), eg |
| That is | (rewrite the sentence) | i.e., namely |
| And the rest | (name the items) | etc., and so on |
| Through, by means of | through, with | via |
| After a time or an event | after, when | once (as a conjunction), as soon as |
| Is necessary | is necessary, must | needs to (in a description), required |
| Make smaller in time | fast, quickly | rapidly, swiftly |
| A computer program | application | app (except "Open in App", "Mac app") |

Technical names that stay as they are: Preview, Scan, Crop, Frame, Holder, Roll, Batch, Queue,
Develop, Densitometer, Histogram, Levels, Curves, Setup, 3F, TIFF, DNG, JPEG, ICC, LUT, dpi, DX,
Print, Flat, FlexColor, Flextight, Imacon, Hasselblad, Finder, Recycle Bin, Trash.

Filler words to remove: please, simply, just, easily, basically, actually, very, really.

## Before and after

| Before | After |
| --- | --- |
| "Costs one holder read per job, and stops the batch if the holder was changed or removed. FlexColor does not check." (note) | Tooltip: "Flexdrum reads the holder before each job. If the holder changed, the batch stops." |
| "Previews and scans appear here. Click to show one; Cmd/Ctrl-click or Shift-click to pick several." | "Your previews and scans show here." Tooltip: "To select more than one, hold { $modifier } or Shift and click." (`$modifier` is Cmd or Ctrl.) |
| "No preview yet: press Preview with the holder in the scanner and it appears in the drawing." | "No preview. Put the holder in the scanner and click Preview." |
| "Errors and warnings are always kept. Debug and Trace can grow the file quickly; it rotates at 5 MB." | Tooltip: "The log always keeps errors and warnings. Debug and Trace make the file large quickly. At 5 MB, a new file starts." |

## Checks

`cargo test -p flexdrum --lib i18n` reads every `en-US` message and its `.tooltip` and `.info`
attributes and fails when:

- a sentence has more than 25 words (a placeable such as `{ $name }` counts as one word);
- a `.tooltip` has more than 25 words, or a message with a `.tooltip` or `.info` has a label of
  more than 4 words;
- a message has a word from the "Do not use" column above, a filler word, "(s)", or a semicolon.

The same sentence and word rules apply to the help topics in `docs/help/`.

`english_style_advisories` also prints likely passive voice (run it with `--nocapture`). It does
not fail, because a program cannot tell a passive from correct text every time. Check -ing words
by eye.

To keep a text that breaks a rule on purpose, put a comment above it that starts with
`ste-ignore:` and gives the reason:

```ftl
# ste-ignore: the macOS menu item has this name
action-hide-others = Hide Others
```
