//! Checks on the English UI text against `docs/style/ui-text.md` (ASD-STE100, issue #483).
//! Test-only: `cargo test -p flexdrum --lib i18n` runs them with the other i18n tests.
//!
//! Each `en-US` message is read with its `.tooltip` and `.info` attributes. A select is checked
//! one variant at a time, and a placeable such as `{ $name }` counts as one word. A message whose
//! comment starts with `ste-ignore:` is skipped.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use fluent_syntax::ast;

/// Longest description sentence, in words (STE: 20 for an instruction, 25 for a description).
const MAX_SENTENCE: usize = 25;
/// Longest label that carries a tooltip or info card.
const MAX_LABEL: usize = 4;
/// Longest tooltip, in words over all its sentences.
const MAX_TOOLTIP: usize = 25;
/// Most sentences in one info card.
const MAX_INFO_SENTENCES: usize = 6;

/// Words from the word list's "Do not use" column that a program can match safely, and filler
/// words. Whole words, any case.
const BANNED: &[&str] = &[
    "pick",
    "picks",
    "picked",
    "picking",
    "choose",
    "chooses",
    "chose",
    "chosen",
    "choosing",
    "appear",
    "appears",
    "appeared",
    "disappear",
    "disappears",
    "insert",
    "inserted",
    "inserts",
    "enable",
    "enabled",
    "enables",
    "disable",
    "disabled",
    "disables",
    "toggle",
    "toggles",
    "begin",
    "begins",
    "began",
    "commence",
    "initiate",
    "abort",
    "aborted",
    "halt",
    "dismiss",
    "erase",
    "wipe",
    "may",
    "might",
    "should",
    "via",
    "e.g.",
    "i.e.",
    "etc.",
    "please",
    "simply",
    "just",
    "easily",
    "basically",
    "actually",
    "really",
    "very",
];

/// One text a person can see: a message value or attribute, with one variant of each select.
struct Text {
    id: String,
    /// None for the value, else the attribute's name.
    attr: Option<String>,
    variants: Vec<String>,
}

fn english() -> (Vec<Text>, BTreeSet<String>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("i18n/en-US");
    let mut texts = Vec::new();
    let mut ignored = BTreeSet::new();
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ftl"))
        .collect();
    files.sort();
    for path in files {
        let src = std::fs::read_to_string(&path).unwrap();
        let res = fluent_syntax::parser::parse(src.as_str()).expect("en-US parses");
        for entry in res.body {
            let ast::Entry::Message(m) = entry else {
                continue;
            };
            let id = m.id.name.to_string();
            let skip = m.comment.as_ref().is_some_and(|c| {
                c.content
                    .iter()
                    .any(|l| l.trim().starts_with("ste-ignore:"))
            });
            if skip {
                ignored.insert(id);
                continue;
            }
            if let Some(v) = &m.value {
                texts.push(Text {
                    id: id.clone(),
                    attr: None,
                    variants: expand(v),
                });
            }
            for a in &m.attributes {
                texts.push(Text {
                    id: id.clone(),
                    attr: Some(a.id.name.to_string()),
                    variants: expand(&a.value),
                });
            }
        }
    }
    (texts, ignored)
}

/// Every way a pattern can read, one select variant at a time (capped, so nested selects stay
/// small). Variables, terms and literals read as one word, `X`.
fn expand(p: &ast::Pattern<&str>) -> Vec<String> {
    let mut out = vec![String::new()];
    for el in &p.elements {
        match el {
            ast::PatternElement::TextElement { value } => {
                for o in &mut out {
                    o.push_str(value);
                }
            }
            ast::PatternElement::Placeable { expression } => {
                let options = expand_expr(expression);
                let mut next = Vec::new();
                for o in &out {
                    for opt in &options {
                        if next.len() < 64 {
                            next.push(format!("{o}{opt}"));
                        }
                    }
                }
                out = next;
            }
        }
    }
    out
}

fn expand_expr(e: &ast::Expression<&str>) -> Vec<String> {
    match e {
        ast::Expression::Select { variants, .. } => {
            variants.iter().flat_map(|v| expand(&v.value)).collect()
        }
        ast::Expression::Inline(ast::InlineExpression::StringLiteral { value }) => {
            // `{" "}` and `{""}` are spacing, not words.
            if value.trim().is_empty() {
                vec![value.to_string()]
            } else {
                vec!["X".into()]
            }
        }
        ast::Expression::Inline(ast::InlineExpression::Placeable { expression }) => {
            expand_expr(expression)
        }
        ast::Expression::Inline(_) => vec!["X".into()],
    }
}

/// Sentences of a text: split after `.`, `!`, `?` or `:` before a space or the end.
fn sentences(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        cur.push(c);
        let end = matches!(c, '.' | '!' | '?' | ':')
            && chars.get(i + 1).is_none_or(|n| n.is_whitespace());
        if end {
            out.push(std::mem::take(&mut cur));
        }
    }
    out.push(cur);
    out.retain(|s| words(s) > 0);
    out
}

/// Words in a sentence. Hyphenated words count once; a token of punctuation alone is no word.
fn words(s: &str) -> usize {
    s.split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_alphanumeric()))
        .count()
}

/// What is wrong with one message, one line per problem.
fn problems(texts: &[&Text]) -> Vec<String> {
    let mut out = Vec::new();
    let has_help = texts
        .iter()
        .any(|t| matches!(t.attr.as_deref(), Some("tooltip" | "info")));
    for t in texts {
        let name = t.attr.as_deref().unwrap_or("value");
        for v in &t.variants {
            for s in sentences(v) {
                let n = words(&s);
                if n > MAX_SENTENCE {
                    out.push(format!("{name}: sentence of {n} words: {}", s.trim()));
                }
            }
            if v.contains(';') {
                out.push(format!("{name}: semicolon"));
            }
            if v.contains("(s)") {
                out.push(format!("{name}: \"(s)\" plural, use a select on the count"));
            }
            for w in v.split(|c: char| c.is_whitespace() || "\"“”(),:;!?/".contains(c)) {
                let lw = w.to_lowercase();
                let bare = lw.trim_end_matches('.');
                if BANNED.contains(&lw.as_str()) || BANNED.contains(&bare) {
                    out.push(format!("{name}: \"{w}\" is not in the word list"));
                }
            }
            match t.attr.as_deref() {
                None if has_help && words(v) > MAX_LABEL => {
                    out.push(format!("label of {} words", words(v)));
                }
                Some("tooltip") if words(v) > MAX_TOOLTIP => {
                    out.push(format!("tooltip of {} words", words(v)));
                }
                Some("info") if sentences(v).len() > MAX_INFO_SENTENCES => {
                    out.push(format!("info card of {} sentences", sentences(v).len()));
                }
                _ => {}
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn by_id(texts: &[Text]) -> BTreeMap<&str, Vec<&Text>> {
    let mut map: BTreeMap<&str, Vec<&Text>> = BTreeMap::new();
    for t in texts {
        map.entry(t.id.as_str()).or_default().push(t);
    }
    map
}

/// Every English message follows the checked rules of `docs/style/ui-text.md`.
#[test]
fn english_follows_the_ui_text_style() {
    let (texts, _) = english();
    let failures: Vec<String> = by_id(&texts)
        .iter()
        .filter_map(|(id, texts)| {
            let p = problems(texts);
            (!p.is_empty()).then(|| format!("{id}:\n    {}", p.join("\n    ")))
        })
        .collect();
    assert!(
        failures.is_empty(),
        "UI text breaks docs/style/ui-text.md (rewrite it, or add `# ste-ignore: <reason>`):\n{}",
        failures.join("\n")
    );
}

/// The help topics under `docs/help/` follow the same sentence and word rules.
#[test]
fn help_follows_the_ui_text_style() {
    use crate::help;
    let mut failures = Vec::new();
    let sections = Text {
        id: "sections".to_string(),
        attr: None,
        variants: help::sections()
            .iter()
            .map(|s| s.title.to_string())
            .collect(),
    };
    let p = problems(&[&sections]);
    if !p.is_empty() {
        failures.push(format!("docs/help/sections.txt:\n    {}", p.join("\n    ")));
    }
    for topic in help::topics() {
        let mut variants = vec![topic.title.to_string(), topic.description.to_string()];
        help::walk(topic.blocks(), &mut |b| match b {
            // Lines of code are not sentences.
            help::Block::Code(_) => {}
            // Each cell stands alone, so a table is not one long sentence.
            help::Block::Table(rows) => {
                variants.extend(rows.iter().flatten().map(|c| help::plain(c)));
            }
            _ => variants.push(b.text()),
        });
        let text = Text {
            id: topic.id.to_string(),
            attr: None,
            variants,
        };
        let p = problems(&[&text]);
        if !p.is_empty() {
            failures.push(format!(
                "docs/help/{}.md:\n    {}",
                text.id,
                p.join("\n    ")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "help text breaks docs/style/ui-text.md:\n{}",
        failures.join("\n")
    );
}

/// Advisory only: likely passive voice and -ing words. Run with `--nocapture` to see them.
#[test]
fn english_style_advisories() {
    const BE: &[&str] = &["is", "are", "was", "were", "be", "been", "being"];
    let (texts, _) = english();
    let mut notes = Vec::new();
    for t in &texts {
        for v in &t.variants {
            let ws: Vec<String> = v
                .split_whitespace()
                .map(|w| {
                    w.trim_matches(|c: char| !c.is_alphanumeric())
                        .to_lowercase()
                })
                .collect();
            for pair in ws.windows(2) {
                if BE.contains(&pair[0].as_str()) && pair[1].ends_with("ed") {
                    notes.push(format!("{}: passive? \"{} {}\"", t.id, pair[0], pair[1]));
                }
            }
        }
    }
    if !notes.is_empty() {
        notes.sort();
        notes.dedup();
        eprintln!("{} style advisories:\n{}", notes.len(), notes.join("\n"));
    }
}

#[test]
fn splits_sentences_and_counts_words() {
    assert_eq!(sentences("One two. Three: four five").len(), 3);
    assert_eq!(sentences("Version 0.1.0 is here.").len(), 1);
    assert_eq!(words("Scan X crops, 35 mm - ok"), 6);
    let p = ast::Pattern {
        elements: vec![ast::PatternElement::TextElement { value: "a b" }],
    };
    assert_eq!(expand(&p), vec!["a b".to_string()]);
}
