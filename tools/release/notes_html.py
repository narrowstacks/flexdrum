#!/usr/bin/env python3
"""Turns a CHANGELOG.md section (Markdown on stdin) into the HTML that the update windows show.

Sparkle (macOS) and WinSparkle (Windows) both show an appcast <description> in a web view and
open a clicked link in the default browser. HTML works on every Sparkle version and macOS that
Flexdrum supports (Sparkle's own Markdown view needs macOS 12), and WinSparkle shows nothing but
HTML. Only what CHANGELOG.md uses is handled: headings, "- " lists (a line indented under an
item continues it), paragraphs, links, `code`, **bold** and issue numbers such as #552, which
link to the issue as they do on GitHub. Everything else is escaped text.

  tools/release/notes.sh 0.1.1 | tools/release/notes_html.py
  tools/release/notes_html.py --test

Standard library only.
"""

import html
import re
import sys

REPO = "https://github.com/narrowstacks/flexdrum"

# The window's text: the system font at the size of the window's other text. No colors, so each
# window keeps its own (Sparkle follows dark mode).
STYLE = (
    "<style>"
    'body{font:13px -apple-system,"Segoe UI",system-ui,sans-serif;margin:8px}'
    "h2,h3,h4{font-size:1.08em;margin:.9em 0 .3em}"
    "ul{margin:.3em 0;padding-left:1.3em}li{margin:.25em 0}p{margin:.4em 0}"
    "code{font-family:ui-monospace,Menlo,Consolas,monospace;font-size:.95em}"
    "</style>"
)

LINK = re.compile(r"\[([^\]]*)\]\(([^)\s]+)\)")
CODE = re.compile(r"`([^`]+)`")
BOLD = re.compile(r"\*\*(.+?)\*\*")
ISSUE = re.compile(r"(?<![\w/#&\[])#(\d+)\b")


def inline(text):
    """One line or paragraph of Markdown as HTML. Code spans and links are cut out first, so
    their text is not read again as Markdown."""
    held = []

    def hold(s):
        held.append(s)
        return f"\0{len(held) - 1}\0"

    def link(m):
        url = m.group(2)
        if not url.startswith(("https://", "http://")):
            return m.group(0)
        return hold(f'<a href="{html.escape(url)}">{bold(m.group(1))}</a>')

    def bold(s):
        return BOLD.sub(r"<strong>\1</strong>", html.escape(s, quote=False))

    def rest(s):
        return ISSUE.sub(lambda m: f'<a href="{REPO}/issues/{m.group(1)}">#{m.group(1)}</a>', bold(s))

    text = CODE.sub(lambda m: hold(f"<code>{html.escape(m.group(1), quote=False)}</code>"), text)
    text = LINK.sub(link, text)
    text = rest(text)
    return re.sub(r"\0(\d+)\0", lambda m: held[int(m.group(1))], text)


def to_html(md):
    """The whole section as an HTML fragment, with the style first."""
    out, para, items = [STYLE], [], []

    def flush():
        if para:
            out.append(f"<p>{inline(' '.join(para))}</p>")
            para.clear()
        if items:
            out.append("<ul>" + "".join(f"<li>{inline(' '.join(i))}</li>" for i in items) + "</ul>")
            items.clear()

    for line in md.splitlines():
        stripped = line.strip()
        heading = re.match(r"(#{1,6})\s+(.*)", stripped)
        bullet = re.match(r"[-*+]\s+(.*)", stripped)
        if not stripped:
            flush()
        elif heading:
            flush()
            level = len(heading.group(1))
            out.append(f"<h{level}>{inline(heading.group(2))}</h{level}>")
        elif bullet and line[:1] not in (" ", "\t"):
            if para:
                flush()
            items.append([bullet.group(1)])
        elif items and (line[:1] in (" ", "\t") or bullet):
            items[-1].append(stripped)  # a continuation, or a nested item kept in its parent
        else:
            if items:
                flush()
            para.append(stripped)
    flush()
    return "".join(out)


def test():
    md = (
        "### Fixed\n\n"
        "- Linux: no crash <with> no fonts (#552).\n"
        "- See [the help](https://example.com/a?b=1&c=2) and run `flexctl #1 **x**`.\n"
        "  It goes on here.\n"
        "- **Bold** and [#520](https://github.com/narrowstacks/flexdrum/issues/520).\n\n"
        "A paragraph, not issue x#3 or a#4.\n"
    )
    got = to_html(md).removeprefix(STYLE)
    want = (
        "<h3>Fixed</h3><ul>"
        f'<li>Linux: no crash &lt;with&gt; no fonts (<a href="{REPO}/issues/552">#552</a>).</li>'
        '<li>See <a href="https://example.com/a?b=1&amp;c=2">the help</a> and run '
        "<code>flexctl #1 **x**</code>. It goes on here.</li>"
        "<li><strong>Bold</strong> and "
        f'<a href="{REPO}/issues/520">#520</a>.</li></ul>'
        "<p>A paragraph, not issue x#3 or a#4.</p>"
    )
    assert got == want, f"\n got: {got}\nwant: {want}"
    assert inline("[x](javascript:alert(1))") == "[x](javascript:alert(1))"
    print("ok")


if __name__ == "__main__":
    if sys.argv[1:] == ["--test"]:
        test()
    else:
        sys.stdout.write(to_html(sys.stdin.read()) + "\n")
