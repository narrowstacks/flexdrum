//! In-app help content: markdown files under `docs/help/`, embedded at build time (`build.rs`
//! lists them, so a new file needs no code change). The website renders the same files at
//! `/docs/<topic id>`, so one text serves both.
//!
//! A topic file starts with a small header between `---` lines:
//!
//! - `title:` the topic title;
//! - `description:` optional one line for search results and the website's link previews;
//! - `section:` a section id from `docs/help/sections.txt` (the topic list groups by it);
//! - `order:` a number that sorts the topic in its section (lowest first, then by title);
//! - `platforms:` optional comma list of `macos`, `windows`, `linux`: the app shows the topic
//!   only on those systems (the website shows all of them);
//! - `web-only: true` keeps the topic out of the app's panel and search (install guides); a
//!   link to it in the app opens its website page;
//! - `elements:` a comma list of UI element ids (the same ids the UI tests use) that the topic
//!   describes: F1 over one of them opens the topic.
//!
//! The body understands `#`/`##` headings, paragraphs, `- ` bullets, `1. ` numbered steps,
//! `![alt](img/name.webp)` pictures on their own line, and inline `**bold**`, `` `code` `` and
//! `[label](target)` links. A line that is only a link shows as a button. `help:topic-id`
//! targets open another topic; `https://` targets open the browser.

use std::sync::OnceLock;

include!(concat!(env!("OUT_DIR"), "/help_sources.rs"));

/// The topic shown when help opens over nothing in particular.
pub const HOME: &str = "welcome";

/// Where the website shows the help topics; a topic's page is this plus its id.
pub const WEB_DOCS: &str = "https://flexdrum.narrowstacks.dev/docs/";

/// The systems a `platforms:` header can name, as `std::env::consts::OS` spells them.
pub const PLATFORMS: &[&str] = &["macos", "windows", "linux"];

pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
}

pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub section: &'static str,
    pub order: i32,
    /// Empty: every system.
    pub platforms: Vec<&'static str>,
    /// Only on the website: the app lists it nowhere and opens links to it in the browser.
    pub web_only: bool,
    /// UI element ids (as in `tid`) this topic describes.
    pub elements: Vec<&'static str>,
    pub body: &'static str,
    parsed: OnceLock<Vec<Block>>,
    words: OnceLock<String>,
}

impl Topic {
    /// The body's blocks, parsed once.
    pub fn blocks(&self) -> &[Block] {
        self.parsed.get_or_init(|| blocks(self.body))
    }

    /// The title, description and body text in lower case, for search.
    fn words(&self) -> &str {
        self.words.get_or_init(|| {
            let mut w = format!("{} {}", self.title, self.description);
            for b in self.blocks() {
                w.push(' ');
                w.push_str(&b.text());
            }
            w.to_lowercase()
        })
    }

    /// Whether the app shows this topic on the system it runs on.
    pub fn for_this_system(&self) -> bool {
        !self.web_only
            && (self.platforms.is_empty() || self.platforms.contains(&std::env::consts::OS))
    }

    /// The topic's page on the website.
    pub fn web_url(&self) -> String {
        format!("{WEB_DOCS}{}", self.id)
    }
}

/// Where a link goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Topic(String),
    Url(String),
}

impl Target {
    fn parse(target: &str) -> Self {
        match target.strip_prefix("help:") {
            Some(id) => Target::Topic(id.to_string()),
            None => Target::Url(target.to_string()),
        }
    }
}

/// One run of text in a paragraph, bullet or step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    Bold(String),
    Code(String),
    Link { label: String, target: Target },
}

/// One rendered piece of a topic body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(Vec<Inline>),
    Bullet(Vec<Inline>),
    /// A numbered step, with its number as written.
    Step(u32, Vec<Inline>),
    /// A picture from `docs/help/img/`: `src` is the path as written (`img/name.webp`).
    Image {
        alt: String,
        src: String,
    },
    /// A line that is only a link to another topic.
    Topic {
        label: String,
        id: String,
    },
    /// A line that is only a link out of the app.
    Link {
        label: String,
        url: String,
    },
}

impl Block {
    /// The words a reader sees, for search and for the text style checks.
    pub fn text(&self) -> String {
        match self {
            Block::Heading(t) => t.clone(),
            Block::Paragraph(i) | Block::Bullet(i) | Block::Step(_, i) => plain(i),
            Block::Image { alt, .. } => alt.clone(),
            Block::Topic { label, .. } | Block::Link { label, .. } => label.clone(),
        }
    }
}

/// The text of inline runs without their marks.
pub fn plain(runs: &[Inline]) -> String {
    runs.iter()
        .map(|r| match r {
            Inline::Text(s) | Inline::Bold(s) | Inline::Code(s) => s.as_str(),
            Inline::Link { label, .. } => label.as_str(),
        })
        .collect()
}

fn parse(id: &'static str, src: &'static str) -> Topic {
    let mut topic = Topic {
        id,
        title: id,
        description: "",
        section: "",
        order: 0,
        platforms: Vec::new(),
        web_only: false,
        elements: Vec::new(),
        body: src,
        parsed: OnceLock::new(),
        words: OnceLock::new(),
    };
    // Line endings may be CRLF (a Windows checkout with `core.autocrlf`).
    let Some(rest) = src
        .strip_prefix("---\n")
        .or_else(|| src.strip_prefix("---\r\n"))
    else {
        return topic;
    };
    let mut end = 0;
    let Some((head, body)) = rest.split_inclusive('\n').find_map(|line| {
        let start = end;
        end += line.len();
        (line.trim_end() == "---").then(|| (&rest[..start], &rest[end..]))
    }) else {
        return topic;
    };
    let list = |v: &'static str| -> Vec<&'static str> {
        v.split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect()
    };
    for line in head.lines() {
        match line.split_once(':') {
            Some(("title", v)) => topic.title = v.trim(),
            Some(("description", v)) => topic.description = v.trim(),
            Some(("section", v)) => topic.section = v.trim(),
            Some(("order", v)) => topic.order = v.trim().parse().unwrap_or(0),
            Some(("platforms", v)) => topic.platforms = list(v),
            Some(("web-only", v)) => topic.web_only = v.trim() == "true",
            Some(("elements", v)) => topic.elements = list(v),
            _ => {}
        }
    }
    topic.body = body;
    topic
}

/// The sections, in the order of `docs/help/sections.txt` (`id = Title` lines, `#` comments).
pub fn sections() -> &'static [Section] {
    static SECTIONS: OnceLock<Vec<Section>> = OnceLock::new();
    SECTIONS.get_or_init(|| {
        SECTIONS_SRC
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(id, title)| Section {
                id: id.trim(),
                title: title.trim(),
            })
            .collect()
    })
}

/// All topics, by section, then order, then title.
pub fn topics() -> &'static [Topic] {
    static TOPICS: OnceLock<Vec<Topic>> = OnceLock::new();
    TOPICS.get_or_init(|| {
        let mut v: Vec<Topic> = SOURCES.iter().map(|(id, src)| parse(id, src)).collect();
        let rank = |s: &str| {
            sections()
                .iter()
                .position(|x| x.id == s)
                .unwrap_or(usize::MAX)
        };
        v.sort_by(|a, b| {
            (rank(a.section), a.order, a.title).cmp(&(rank(b.section), b.order, b.title))
        });
        v
    })
}

pub fn topic(id: &str) -> Option<&'static Topic> {
    topics().iter().find(|t| t.id == id)
}

/// The topics of a section that the app shows on this system.
pub fn section_topics(section: &str) -> impl Iterator<Item = &'static Topic> {
    let section = section.to_string();
    topics()
        .iter()
        .filter(move |t| t.section == section && t.for_this_system())
}

/// The topic that describes a UI element id.
pub fn for_element(element: &str) -> Option<&'static Topic> {
    topics().iter().find(|t| t.elements.contains(&element))
}

/// The id of a UI element that a topic claims, kept for the life of the app; none when no topic
/// claims it. Lets code that builds an id at run time (`section-film`) mark the element for F1.
pub fn claimed(element: &str) -> Option<&'static str> {
    for_element(element)?
        .elements
        .iter()
        .copied()
        .find(|e| *e == element)
}

/// The picture bytes for an image path as a topic writes it (`img/name.webp`).
pub fn image(src: &str) -> Option<&'static [u8]> {
    IMAGES.iter().find(|(p, _)| *p == src).map(|(_, b)| *b)
}

/// The topics shown on this system that contain every word of `query`: title matches first.
pub fn search(query: &str) -> Vec<&'static Topic> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(bool, &'static Topic)> = topics()
        .iter()
        .filter(|t| t.for_this_system())
        .filter_map(|t| {
            let title = t.title.to_lowercase();
            let text = t.words();
            words
                .iter()
                .all(|w| text.contains(w.as_str()))
                .then(|| (words.iter().all(|w| title.contains(w.as_str())), t))
        })
        .collect();
    // Stable: topics keep their list order inside each group.
    hits.sort_by_key(|(in_title, _)| !in_title);
    hits.into_iter().map(|(_, t)| t).collect()
}

/// A line that is only `[label](target)`.
fn link_line(line: &str) -> Option<(&str, &str)> {
    let inner = line.strip_prefix('[')?;
    let (label, rest) = inner.split_once("](")?;
    let target = rest.strip_suffix(')')?;
    (!label.contains(']') && !target.contains(')')).then_some((label, target))
}

/// `1. text`: the number and the text.
fn step_line(line: &str) -> Option<(u32, &str)> {
    let (n, rest) = line.split_once(". ")?;
    (!n.is_empty() && n.len() <= 3 && n.bytes().all(|b| b.is_ascii_digit()))
        .then(|| Some((n.parse().ok()?, rest.trim())))
        .flatten()
}

/// The inline runs of a line of text: `**bold**`, `` `code` `` and `[label](target)`.
/// A mark without its end is plain text.
pub fn inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    let flush = |plain: &mut String, out: &mut Vec<Inline>| {
        if !plain.is_empty() {
            out.push(Inline::Text(std::mem::take(plain)));
        }
    };
    while let Some(c) = rest.chars().next() {
        if let Some(r) = rest.strip_prefix("**")
            && let Some((b, after)) = r.split_once("**")
            && !b.is_empty()
        {
            flush(&mut plain, &mut out);
            out.push(Inline::Bold(b.to_string()));
            rest = after;
        } else if let Some(r) = rest.strip_prefix('`')
            && let Some((code, after)) = r.split_once('`')
            && !code.is_empty()
        {
            flush(&mut plain, &mut out);
            out.push(Inline::Code(code.to_string()));
            rest = after;
        } else if let Some(r) = rest.strip_prefix('[')
            && let Some((label, r)) = r.split_once("](")
            && let Some((target, after)) = r.split_once(')')
            && !label.contains('[')
            && !label.is_empty()
        {
            flush(&mut plain, &mut out);
            out.push(Inline::Link {
                label: label.to_string(),
                target: Target::parse(target),
            });
            rest = after;
        } else {
            plain.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut plain, &mut out);
    out
}

pub fn blocks(body: &str) -> Vec<Block> {
    /// The block that later lines of text continue.
    enum Open {
        None,
        Para(String),
        Bullet(String),
        Step(u32, String),
    }
    fn close(open: &mut Open, out: &mut Vec<Block>) {
        match std::mem::replace(open, Open::None) {
            Open::None => {}
            Open::Para(s) => out.push(Block::Paragraph(inlines(&s))),
            Open::Bullet(s) => out.push(match link_line(&s) {
                Some((label, target)) if !label.is_empty() => link_block(label, target),
                _ => Block::Bullet(inlines(&s)),
            }),
            Open::Step(n, s) => out.push(Block::Step(n, inlines(&s))),
        }
    }
    let mut out = Vec::new();
    let mut open = Open::None;
    for line in body.lines().map(str::trim) {
        if line.is_empty() {
            close(&mut open, &mut out);
        } else if let Some(h) = line
            .trim_start_matches('#')
            .strip_prefix(' ')
            .filter(|_| line.starts_with('#'))
        {
            close(&mut open, &mut out);
            out.push(Block::Heading(h.trim().to_string()));
        } else if let Some(b) = line.strip_prefix("- ") {
            close(&mut open, &mut out);
            open = Open::Bullet(b.trim().to_string());
        } else if let Some((n, s)) = step_line(line) {
            close(&mut open, &mut out);
            open = Open::Step(n, s.to_string());
        } else if let Some((alt, src)) = line.strip_prefix('!').and_then(link_line) {
            close(&mut open, &mut out);
            out.push(Block::Image {
                alt: alt.to_string(),
                src: src.to_string(),
            });
        } else if let (Open::None, Some((label, target))) = (&open, link_line(line)) {
            out.push(link_block(label, target));
        } else {
            match &mut open {
                Open::Para(s) | Open::Bullet(s) | Open::Step(_, s) => {
                    s.push(' ');
                    s.push_str(line);
                }
                Open::None => open = Open::Para(line.to_string()),
            }
        }
    }
    close(&mut open, &mut out);
    out
}

fn link_block(label: &str, target: &str) -> Block {
    match Target::parse(target) {
        Target::Topic(id) => Block::Topic {
            label: label.to_string(),
            id,
        },
        Target::Url(url) => Block::Link {
            label: label.to_string(),
            url,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn every_help_file_is_embedded() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/help");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(id) = name.strip_suffix(".md") {
                assert!(topic(id).is_some(), "docs/help/{name} is not embedded");
            }
        }
    }

    #[test]
    fn topics_are_well_formed() {
        assert!(topic(HOME).is_some());
        let mut seen = Vec::new();
        for t in topics() {
            assert_ne!(t.title, t.id, "{} has no title header", t.id);
            assert!(!t.body.starts_with("---"), "{} header not closed", t.id);
            assert!(!t.body.contains('\u{2014}'), "{} has an em dash", t.id);
            assert!(
                !(t.web_only && !t.elements.is_empty()),
                "{}: a web-only topic cannot claim UI elements",
                t.id
            );
            assert!(
                sections().iter().any(|s| s.id == t.section),
                "{}: section {:?} is not in sections.txt",
                t.id,
                t.section
            );
            for p in &t.platforms {
                assert!(PLATFORMS.contains(p), "{}: unknown platform {p}", t.id);
            }
            for e in &t.elements {
                assert!(!seen.contains(e), "element {e} claimed twice");
                seen.push(*e);
            }
            let check = |target: &Target| match target {
                Target::Topic(id) => assert!(topic(id).is_some(), "{}: {id} missing", t.id),
                Target::Url(url) => assert!(url.starts_with("https://"), "{}: {url}", t.id),
            };
            for b in blocks(t.body) {
                match &b {
                    Block::Topic { id, .. } => check(&Target::Topic(id.clone())),
                    Block::Link { url, .. } => check(&Target::Url(url.clone())),
                    Block::Image { src, alt } => {
                        assert!(image(src).is_some(), "{}: picture {src} missing", t.id);
                        assert!(!alt.is_empty(), "{}: picture {src} has no alt text", t.id);
                    }
                    Block::Paragraph(i) | Block::Bullet(i) | Block::Step(_, i) => {
                        for r in i {
                            if let Inline::Link { target, .. } = r {
                                check(target);
                            }
                        }
                    }
                    Block::Heading(_) => {}
                }
            }
        }
    }

    #[test]
    fn help_pictures_are_small() {
        let total: usize = IMAGES.iter().map(|(_, b)| b.len()).sum();
        assert!(
            total <= 3 * 1024 * 1024,
            "help pictures are {total} bytes; the limit is 3 MB"
        );
    }

    /// F1 finds a claimed element only if the code marks it with `help_id` or `help_area`;
    /// inspector sections (`section-*`) are marked by their header, for every section.
    #[test]
    fn claimed_elements_are_marked_for_f1() {
        fn sources(dir: &std::path::Path, out: &mut String) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    sources(&path, out);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    out.push_str(&std::fs::read_to_string(&path).unwrap());
                }
            }
        }
        let mut code = String::new();
        sources(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut code,
        );
        let code: String = code.split_whitespace().collect();
        // The toolbar marks each mode tab with its id from a `match`.
        let modes = ["mode-scan", "library", "mode-edit"];
        assert!(code.contains("help_area(id,tab(id,"));
        for t in topics() {
            for e in t.elements.iter().filter(|e| !e.starts_with("section-")) {
                if modes.contains(e) {
                    continue;
                }
                assert!(
                    code.contains(&format!("help_id(\"{e}\""))
                        || code.contains(&format!("help_area(\"{e}\"")),
                    "{}: element {e} is not marked with help_id or help_area",
                    t.id
                );
            }
        }
        assert_eq!(claimed("viewer-card"), Some("viewer-card"));
        assert_eq!(claimed("no-such-element"), None);
    }

    #[test]
    fn elements_find_their_topic() {
        assert_eq!(for_element("viewer-card").map(|t| t.id), Some("viewer"));
        assert!(for_element("no-such-element").is_none());
    }

    #[test]
    fn crlf_headers_parse() {
        let t = parse(
            "x",
            "---\r\ntitle: X\r\nsection: s\r\norder: 3\r\nplatforms: macos, linux\r\nelements: a, b\r\n---\r\nbody\r\n",
        );
        assert_eq!(t.title, "X");
        assert_eq!(t.section, "s");
        assert_eq!(t.order, 3);
        assert_eq!(t.platforms, vec!["macos", "linux"]);
        assert_eq!(t.elements, vec!["a", "b"]);
        assert_eq!(t.body, "body\r\n");
    }

    #[test]
    fn body_blocks() {
        let b = blocks(
            "# T\n\nline one\nline two\n\n- item\n  goes on\n- [Go](help:viewer)\n\n[Out](https://x.y)\n\n1. First\n2. Second\n\n![A picture](img/x.webp)\n",
        );
        assert_eq!(
            b,
            vec![
                Block::Heading("T".into()),
                Block::Paragraph(vec![text("line one line two")]),
                Block::Bullet(vec![text("item goes on")]),
                Block::Topic {
                    label: "Go".into(),
                    id: "viewer".into()
                },
                Block::Link {
                    label: "Out".into(),
                    url: "https://x.y".into()
                },
                Block::Step(1, vec![text("First")]),
                Block::Step(2, vec![text("Second")]),
                Block::Image {
                    alt: "A picture".into(),
                    src: "img/x.webp".into()
                },
            ]
        );
    }

    #[test]
    fn inline_marks() {
        assert_eq!(
            inlines("Select **Scan** and type `flexctl` in [Help](help:welcome)."),
            vec![
                text("Select "),
                Inline::Bold("Scan".into()),
                text(" and type "),
                Inline::Code("flexctl".into()),
                text(" in "),
                Inline::Link {
                    label: "Help".into(),
                    target: Target::Topic("welcome".into())
                },
                text("."),
            ]
        );
        // A mark without its end stays text.
        assert_eq!(inlines("2 ** 3 and `x"), vec![text("2 ** 3 and `x")]);
        assert_eq!(plain(&inlines("a **b** `c`")), "a b c");
    }

    #[test]
    fn a_number_is_not_always_a_step() {
        assert!(!matches!(&blocks("2026. A year.")[0], Block::Step(..)));
        assert!(matches!(&blocks("10. Ten")[0], Block::Step(10, _)));
    }

    #[test]
    fn search_finds_title_matches_first() {
        let hits = search("viewer");
        assert_eq!(hits.first().map(|t| t.id), Some("viewer"));
        assert!(search("   ").is_empty());
        // Install guides are on the website only.
        assert!(search("install").iter().all(|t| !t.web_only));
        assert!(topic("install-macos").is_some_and(|t| t.web_only && !t.for_this_system()));
        assert!(search("zzqx-no-such-word").is_empty());
    }
}
