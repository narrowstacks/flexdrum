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
//! The body is Markdown as the website reads it (CommonMark with GitHub's tables, strikethrough
//! and bare links); `docs/agents/help.md` lists what a topic can use. A line that is only a link
//! shows as a button. `help:topic-id` targets open another topic; `https://` targets open the
//! browser.

use std::sync::OnceLock;

use markdown::mdast::Node;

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
            walk(self.blocks(), &mut |b| {
                w.push(' ');
                w.push_str(&b.text());
            });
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

/// How a run of text looks. Marks combine, as in `***bold italic***`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
}

/// One run of text with the same look and the same link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub marks: Marks,
    pub link: Option<Target>,
}

/// One rendered piece of a topic body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    /// A heading and its level, 1 to 6.
    Heading(u8, Vec<Run>),
    Paragraph(Vec<Run>),
    /// Bullets, or numbered steps from `start`. An item holds blocks, so lists can nest.
    List {
        start: Option<u32>,
        items: Vec<Vec<Block>>,
    },
    Quote(Vec<Block>),
    /// Lines of code or commands, as written.
    Code(String),
    /// The first row is the header.
    Table(Vec<Vec<Vec<Run>>>),
    /// A line between two parts.
    Rule,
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
    /// The words of this block alone that a reader sees; [`walk`] reaches the blocks inside it.
    pub fn text(&self) -> String {
        match self {
            Block::Heading(_, runs) | Block::Paragraph(runs) => plain(runs),
            Block::List { .. } | Block::Quote(_) | Block::Rule => String::new(),
            Block::Code(t) => t.clone(),
            Block::Table(rows) => {
                let cells: Vec<String> = rows.iter().flatten().map(|c| plain(c)).collect();
                cells.join(" ")
            }
            Block::Image { alt, .. } => alt.clone(),
            Block::Topic { label, .. } | Block::Link { label, .. } => label.clone(),
        }
    }
}

/// Calls `f` for every block in reading order, also those inside lists and quotes.
pub fn walk(blocks: &[Block], f: &mut impl FnMut(&Block)) {
    for b in blocks {
        f(b);
        match b {
            Block::List { items, .. } => items.iter().for_each(|i| walk(i, f)),
            Block::Quote(inner) => walk(inner, f),
            _ => {}
        }
    }
}

/// The text of runs without their marks.
pub fn plain(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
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

/// The blocks of a topic body.
pub fn blocks(body: &str) -> Vec<Block> {
    read(body).0
}

/// The blocks of a topic body, and the Markdown in it that the app cannot show (HTML,
/// footnotes and the like), which a test refuses.
fn read(body: &str) -> (Vec<Block>, Vec<String>) {
    let mut reader = Reader {
        body,
        unknown: Vec::new(),
    };
    // Only MDX, which is off, can fail to parse.
    let blocks = match markdown::to_mdast(body, &markdown::ParseOptions::gfm()) {
        Ok(Node::Root(root)) => reader.blocks(&root.children),
        _ => Vec::new(),
    };
    (blocks, reader.unknown)
}

struct Reader<'a> {
    body: &'a str,
    unknown: Vec<String>,
}

impl Reader<'_> {
    /// Notes Markdown that the app cannot show, and gives its source to show instead.
    fn unknown(&mut self, node: &Node) -> String {
        let source = node
            .position()
            .and_then(|p| self.body.get(p.start.offset..p.end.offset))
            .unwrap_or_default()
            .to_string();
        self.unknown.push(source.clone());
        source
    }

    fn blocks(&mut self, nodes: &[Node]) -> Vec<Block> {
        nodes.iter().map(|n| self.block(n)).collect()
    }

    fn block(&mut self, node: &Node) -> Block {
        match node {
            Node::Heading(h) => Block::Heading(h.depth, self.runs(&h.children)),
            Node::Paragraph(p) => match p.children.as_slice() {
                [Node::Image(i)] => Block::Image {
                    alt: i.alt.clone(),
                    src: i.url.clone(),
                },
                [Node::Link(l)] => link_block(&plain(&self.runs(&l.children)), &l.url),
                children => Block::Paragraph(self.runs(children)),
            },
            Node::List(l) => Block::List {
                start: l.ordered.then(|| l.start.unwrap_or(1)),
                items: l
                    .children
                    .iter()
                    .map(|item| match item {
                        Node::ListItem(i) if i.checked.is_none() => self.blocks(&i.children),
                        other => vec![Block::Paragraph(vec![Run {
                            text: self.unknown(other),
                            marks: Marks::default(),
                            link: None,
                        }])],
                    })
                    .collect(),
            },
            Node::Blockquote(q) => Block::Quote(self.blocks(&q.children)),
            Node::Code(c) => Block::Code(c.value.clone()),
            Node::ThematicBreak(_) => Block::Rule,
            Node::Table(t) => {
                let mut rows: Vec<Vec<Vec<Run>>> = t
                    .children
                    .iter()
                    .filter_map(Node::children)
                    .map(|cells| {
                        cells
                            .iter()
                            .map(|c| self.runs(c.children().map_or(&[], Vec::as_slice)))
                            .collect()
                    })
                    .collect();
                // As on GitHub, the header sets the number of cells in each row.
                let columns = rows.first().map_or(0, Vec::len);
                rows.iter_mut().for_each(|r| r.resize(columns, Vec::new()));
                Block::Table(rows)
            }
            other => Block::Paragraph(vec![Run {
                text: self.unknown(other),
                marks: Marks::default(),
                link: None,
            }]),
        }
    }

    fn runs(&mut self, nodes: &[Node]) -> Vec<Run> {
        let mut out = Vec::new();
        self.add_runs(nodes, Marks::default(), None, &mut out);
        out
    }

    fn add_runs(
        &mut self,
        nodes: &[Node],
        marks: Marks,
        link: Option<&Target>,
        out: &mut Vec<Run>,
    ) {
        for node in nodes {
            let (text, marks) = match node {
                // A line break in the file is a space; the text wraps to the panel.
                Node::Text(t) => (t.value.replace("\r\n", " ").replace('\n', " "), marks),
                Node::Break(_) => ("\n".to_string(), marks),
                Node::InlineCode(c) => (
                    c.value.clone(),
                    Marks {
                        code: true,
                        ..marks
                    },
                ),
                Node::Strong(n) => {
                    let marks = Marks {
                        bold: true,
                        ..marks
                    };
                    self.add_runs(&n.children, marks, link, out);
                    continue;
                }
                Node::Emphasis(n) => {
                    let marks = Marks {
                        italic: true,
                        ..marks
                    };
                    self.add_runs(&n.children, marks, link, out);
                    continue;
                }
                Node::Delete(n) => {
                    let marks = Marks {
                        strike: true,
                        ..marks
                    };
                    self.add_runs(&n.children, marks, link, out);
                    continue;
                }
                Node::Link(l) => {
                    self.add_runs(&l.children, marks, Some(&Target::parse(&l.url)), out);
                    continue;
                }
                other => (self.unknown(other), marks),
            };
            out.push(Run {
                text,
                marks,
                link: link.cloned(),
            });
        }
    }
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

    fn run(s: &str, marks: Marks) -> Run {
        Run {
            text: s.into(),
            marks,
            link: None,
        }
    }

    fn text(s: &str) -> Run {
        run(s, Marks::default())
    }

    fn para(s: &str) -> Block {
        Block::Paragraph(vec![text(s)])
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
            let check_runs = |runs: &[Run]| {
                runs.iter().filter_map(|r| r.link.as_ref()).for_each(check);
            };
            let (blocks, unknown) = read(t.body);
            assert!(
                unknown.is_empty(),
                "{}: the app cannot show {unknown:?} (docs/agents/help.md)",
                t.id
            );
            walk(&blocks, &mut |b| match b {
                Block::Topic { id, .. } => check(&Target::Topic(id.clone())),
                Block::Link { url, .. } => check(&Target::Url(url.clone())),
                Block::Image { src, alt } => {
                    assert!(image(src).is_some(), "{}: picture {src} missing", t.id);
                    assert!(!alt.is_empty(), "{}: picture {src} has no alt text", t.id);
                }
                Block::Heading(_, runs) | Block::Paragraph(runs) => check_runs(runs),
                Block::Table(rows) => rows.iter().flatten().for_each(|c| check_runs(c)),
                Block::List { .. } | Block::Quote(_) | Block::Code(_) | Block::Rule => {}
            });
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
            "# T\n\nline one\nline two\n\n- item\n  goes on\n- [Go](help:viewer)\n\n[Out](https://x.y)\n\n1. First\n2. Second\n\n![A picture](img/x.webp)\n\n### Small\n",
        );
        assert_eq!(
            b,
            vec![
                Block::Heading(1, vec![text("T")]),
                para("line one line two"),
                Block::List {
                    start: None,
                    items: vec![
                        vec![para("item goes on")],
                        vec![Block::Topic {
                            label: "Go".into(),
                            id: "viewer".into()
                        }],
                    ],
                },
                Block::Link {
                    label: "Out".into(),
                    url: "https://x.y".into()
                },
                Block::List {
                    start: Some(1),
                    items: vec![vec![para("First")], vec![para("Second")]],
                },
                Block::Image {
                    alt: "A picture".into(),
                    src: "img/x.webp".into()
                },
                Block::Heading(3, vec![text("Small")]),
            ]
        );
    }

    #[test]
    fn nested_lists_quotes_code_and_tables() {
        let b = blocks(
            "3. Step\n   - Inner\n\n> Quoted\n\n```sh\nflexctl scan\n  --sim\n```\n\n---\n\n| A | B |\n| - | - |\n| 1 | 2 |\n",
        );
        let row = |a: &str, b: &str| vec![vec![text(a)], vec![text(b)]];
        assert_eq!(
            b,
            vec![
                Block::List {
                    start: Some(3),
                    items: vec![vec![
                        para("Step"),
                        Block::List {
                            start: None,
                            items: vec![vec![para("Inner")]],
                        },
                    ]],
                },
                Block::Quote(vec![para("Quoted")]),
                Block::Code("flexctl scan\n  --sim".into()),
                Block::Rule,
                Block::Table(vec![row("A", "B"), row("1", "2")]),
            ]
        );
        let mut words = Vec::new();
        walk(&b, &mut |b| words.push(b.text()));
        words.retain(|w| !w.is_empty());
        assert_eq!(
            words,
            [
                "Step",
                "Inner",
                "Quoted",
                "flexctl scan\n  --sim",
                "A B 1 2"
            ]
        );
    }

    #[test]
    fn table_rows_have_the_cells_of_the_header() {
        let b = blocks("| A | B |\n| - | - |\n| 1 |\n| 1 | 2 | 3 |\n");
        let cell = |s: &str| vec![text(s)];
        assert_eq!(
            b,
            vec![Block::Table(vec![
                vec![cell("A"), cell("B")],
                vec![cell("1"), vec![]],
                vec![cell("1"), cell("2")],
            ])]
        );
    }

    #[test]
    fn inline_marks() {
        let runs = |s: &str| match blocks(s).remove(0) {
            Block::Paragraph(runs) => runs,
            b => panic!("{b:?}"),
        };
        let bold = Marks {
            bold: true,
            ..Marks::default()
        };
        assert_eq!(
            runs("Select **Scan** or `flexctl` in [Help](help:welcome), *now* ~~later~~."),
            vec![
                text("Select "),
                run("Scan", bold),
                text(" or "),
                run(
                    "flexctl",
                    Marks {
                        code: true,
                        ..Marks::default()
                    }
                ),
                text(" in "),
                Run {
                    link: Some(Target::Topic("welcome".into())),
                    ..text("Help")
                },
                text(", "),
                run(
                    "now",
                    Marks {
                        italic: true,
                        ..Marks::default()
                    }
                ),
                text(" "),
                run(
                    "later",
                    Marks {
                        strike: true,
                        ..Marks::default()
                    }
                ),
                text("."),
            ]
        );
        // Marks combine, also inside a link.
        assert_eq!(
            runs("See ***both***")[1].marks,
            Marks {
                italic: true,
                ..bold
            }
        );
        let linked = &runs("See [**Scan**](help:modes)")[1];
        assert!(linked.marks.bold && linked.link.is_some());
        // A mark without its end stays text.
        assert_eq!(runs("2 ** 3 and `x"), vec![text("2 ** 3 and `x")]);
        assert_eq!(plain(&runs("a **b** `c`")), "a b c");
    }

    #[test]
    fn markdown_the_app_cannot_show_is_reported() {
        assert_eq!(read("Press <kbd>F1</kbd> now").1, ["<kbd>", "</kbd>"]);
        assert_eq!(read("- [x] done").1, ["- [x] done"]);
        assert!(read("Type `<version>` here").1.is_empty());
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
