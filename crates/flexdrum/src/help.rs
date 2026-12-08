//! In-app help content: markdown files under `docs/help/`, embedded at build time.
//!
//! A topic file starts with a small header between `---` lines (`title:` and `elements:`, a
//! comma list of UI element ids, the same ids the UI tests use) followed by the body. The body
//! understands `#`/`##` headings, paragraphs, `- ` bullets, and a line that is only a link:
//! `[label](help:topic-id)` opens another topic and `[label](https://...)` opens the browser.
//!
//! To add a topic, create the file and list it in [`SOURCES`]; a test fails if one is missing.

use std::sync::OnceLock;

/// Every help file, embedded. The file name (without `.md`) is the topic id.
const SOURCES: &[(&str, &str)] = &[
    ("welcome", include_str!("../../../docs/help/welcome.md")),
    ("viewer", include_str!("../../../docs/help/viewer.md")),
    ("shortcuts", include_str!("../../../docs/help/shortcuts.md")),
];

/// The topic shown when help opens over nothing in particular.
pub const HOME: &str = "welcome";

pub struct Topic {
    pub id: &'static str,
    pub title: &'static str,
    /// UI element ids (as in `tid`) this topic describes.
    pub elements: Vec<&'static str>,
    pub body: &'static str,
}

/// One rendered piece of a topic body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    Bullet(String),
    /// A link to another topic.
    Topic {
        label: String,
        id: String,
    },
    /// A link out of the app.
    Link {
        label: String,
        url: String,
    },
}

fn parse(id: &'static str, src: &'static str) -> Topic {
    let mut topic = Topic {
        id,
        title: id,
        elements: Vec::new(),
        body: src,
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
    for line in head.lines() {
        match line.split_once(':') {
            Some(("title", v)) => topic.title = v.trim(),
            Some(("elements", v)) => {
                topic.elements = v
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            _ => {}
        }
    }
    topic.body = body;
    topic
}

/// All topics, in the order of [`SOURCES`].
pub fn topics() -> &'static [Topic] {
    static TOPICS: OnceLock<Vec<Topic>> = OnceLock::new();
    TOPICS.get_or_init(|| SOURCES.iter().map(|(id, src)| parse(id, src)).collect())
}

pub fn topic(id: &str) -> Option<&'static Topic> {
    topics().iter().find(|t| t.id == id)
}

/// The topic that describes a UI element id.
pub fn for_element(element: &str) -> Option<&'static Topic> {
    topics().iter().find(|t| t.elements.contains(&element))
}

/// A line that is only `[label](target)`.
fn link_line(line: &str) -> Option<(&str, &str)> {
    let inner = line.strip_prefix('[')?;
    let (label, rest) = inner.split_once("](")?;
    let target = rest.strip_suffix(')')?;
    (!label.contains(']') && !target.contains(')')).then_some((label, target))
}

pub fn blocks(body: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para = String::new();
    fn flush(para: &mut String, out: &mut Vec<Block>) {
        if !para.is_empty() {
            out.push(Block::Paragraph(std::mem::take(para)));
        }
    }
    for line in body.lines().map(str::trim) {
        if line.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some(h) = line
            .trim_start_matches('#')
            .strip_prefix(' ')
            .filter(|_| line.starts_with('#'))
        {
            flush(&mut para, &mut out);
            out.push(Block::Heading(h.trim().to_string()));
        } else if let Some(b) = line.strip_prefix("- ") {
            flush(&mut para, &mut out);
            match link_line(b.trim()) {
                Some(("", _)) | None => out.push(Block::Bullet(b.trim().to_string())),
                Some((label, target)) => out.push(link_block(label, target)),
            }
        } else if let Some((label, target)) = link_line(line) {
            flush(&mut para, &mut out);
            out.push(link_block(label, target));
        } else {
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(line);
        }
    }
    flush(&mut para, &mut out);
    out
}

fn link_block(label: &str, target: &str) -> Block {
    match target.strip_prefix("help:") {
        Some(id) => Block::Topic {
            label: label.to_string(),
            id: id.to_string(),
        },
        None => Block::Link {
            label: label.to_string(),
            url: target.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_help_file_is_embedded() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/help");
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().into_string().unwrap();
            if let Some(id) = name.strip_suffix(".md") {
                assert!(topic(id).is_some(), "docs/help/{name} is not in SOURCES");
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
            for e in &t.elements {
                assert!(!seen.contains(e), "element {e} claimed twice");
                seen.push(*e);
            }
            for b in blocks(t.body) {
                match b {
                    Block::Topic { id, .. } => assert!(topic(&id).is_some(), "{id} missing"),
                    Block::Link { url, .. } => assert!(url.starts_with("https://"), "{url}"),
                    _ => {}
                }
            }
        }
    }

    #[test]
    fn elements_find_their_topic() {
        assert_eq!(for_element("viewer-card").map(|t| t.id), Some("viewer"));
        assert!(for_element("no-such-element").is_none());
    }

    #[test]
    fn crlf_headers_parse() {
        let t = parse("x", "---\r\ntitle: X\r\nelements: a, b\r\n---\r\nbody\r\n");
        assert_eq!(t.title, "X");
        assert_eq!(t.elements, vec!["a", "b"]);
        assert_eq!(t.body, "body\r\n");
    }

    #[test]
    fn body_blocks() {
        let b = blocks(
            "# T\n\nline one\nline two\n\n- item\n- [Go](help:viewer)\n[Out](https://x.y)\n",
        );
        assert_eq!(
            b,
            vec![
                Block::Heading("T".into()),
                Block::Paragraph("line one line two".into()),
                Block::Bullet("item".into()),
                Block::Topic {
                    label: "Go".into(),
                    id: "viewer".into()
                },
                Block::Link {
                    label: "Out".into(),
                    url: "https://x.y".into()
                },
            ]
        );
    }
}
