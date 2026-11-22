//! The Markdown subset used in notes (plan.md §5, step 39), without egui: parsing into
//! blocks and styled spans (drawn by `ui/markdown.rs`), and the edits behind the toolbar
//! buttons in Prepare mode.
//!
//! Supported:
//!
//! ```markdown
//! # Heading (#, ##, ###, …; in the notes file a note's own ## lines are saved indented)
//! **bold**  __bold__  *italic*  _italic_  `code`  \*not italic\*
//! - bullet (also * and +), indented by two spaces per level
//! 1. numbered (also 1))
//! > quote
//! --- (a line)
//! ```text
//! fenced code
//! ```
//! ```
//!
//! Unlike standard Markdown, every line break is kept (notes are written line by line;
//! joining lines into one paragraph would surprise). A blank line gives a small gap.

use std::ops::Range;

/// A piece of text with one style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
}

/// What kind of line a block is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// A line of text; `indent` levels (two spaces each), e.g. under a list item.
    Text { indent: u8 },
    /// `#` = 1, `###` = 3, …
    Heading(u8),
    Bullet { depth: u8 },
    /// `number` as written ("1", "2" …).
    Numbered { depth: u8, number: String },
    Quote,
    /// A line inside a fenced code block (one span, not styled).
    Code,
    /// `---`, `***` or `___`.
    Rule,
    /// An empty line.
    Blank,
}

/// One line of the note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub spans: Vec<Span>,
}

/// Splits a note into blocks, one per line.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut in_fence = false;
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            blocks.push(Block {
                kind: Kind::Code,
                spans: vec![Span {
                    text: line.to_owned(),
                    code: true,
                    ..Span::default()
                }],
            });
            continue;
        }
        blocks.push(parse_line(line));
    }
    blocks
}

/// Indent levels from leading spaces (two per level, a tab counts as one level).
fn depth(line: &str) -> u8 {
    let mut spaces = 0;
    for c in line.chars() {
        match c {
            ' ' => spaces += 1,
            '\t' => spaces += 2,
            _ => break,
        }
    }
    u8::try_from(spaces / 2).unwrap_or(u8::MAX)
}

fn parse_line(line: &str) -> Block {
    let trimmed = line.trim_start();
    let block = |kind, rest: &str| Block {
        kind,
        spans: inline(rest),
    };
    if trimmed.trim().is_empty() {
        return Block {
            kind: Kind::Blank,
            spans: Vec::new(),
        };
    }
    let compact: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() >= 3
        && ["-", "*", "_"].iter().any(|m| compact.chars().all(|c| m.starts_with(c)))
    {
        return Block {
            kind: Kind::Rule,
            spans: Vec::new(),
        };
    }
    if let Some((level, rest)) = heading(trimmed) {
        return block(Kind::Heading(level), rest);
    }
    if let Some(rest) = trimmed.strip_prefix("> ").or_else(|| trimmed.strip_prefix('>')) {
        return block(Kind::Quote, rest);
    }
    let depth = depth(line);
    if let Some(rest) = bullet(trimmed) {
        return block(Kind::Bullet { depth }, rest);
    }
    if let Some((number, rest)) = numbered(trimmed) {
        return block(
            Kind::Numbered {
                depth,
                number: number.to_owned(),
            },
            rest,
        );
    }
    block(Kind::Text { indent: depth }, trimmed)
}

/// `### text` → (3, "text").
fn heading(line: &str) -> Option<(u8, &str)> {
    let hashes = line.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    let text = rest.strip_prefix(' ').or_else(|| rest.is_empty().then_some(""))?;
    Some((hashes as u8, text.trim()))
}

/// `- text` → "text".
fn bullet(line: &str) -> Option<&str> {
    ["- ", "* ", "+ "].iter().find_map(|m| line.strip_prefix(m))
}

/// `12. text` → ("12", "text").
fn numbered(line: &str) -> Option<(&str, &str)> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 9 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))?;
    Some((&line[..digits], rest))
}

/// Inline styles: `**bold**`, `*italic*`, `` `code` ``, `\` escapes. A marker only opens
/// if it is closed later on the line and is followed by a non-space (so `5 * 3` stays
/// text); `_` inside a word (`snake_case`) is text.
pub fn inline(text: &str) -> Vec<Span> {
    let chars: Vec<char> = text.chars().collect();
    let mut spans: Vec<Span> = Vec::new();
    let (mut bold, mut italic) = (false, false);
    let mut buf = String::new();
    let flush = |buf: &mut String, spans: &mut Vec<Span>, bold: bool, italic: bool, code: bool| {
        if buf.is_empty() {
            return;
        }
        match spans.last_mut() {
            Some(last) if (last.bold, last.italic, last.code) == (bold, italic, code) => last.text.push_str(buf),
            _ => spans.push(Span {
                text: buf.clone(),
                bold,
                italic,
                code,
            }),
        }
        buf.clear();
    };
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && chars.get(i + 1).is_some_and(|n| n.is_ascii_punctuation()) {
            buf.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '`'
            && let Some(len) = chars[i + 1..].iter().position(|&n| n == '`')
        {
            flush(&mut buf, &mut spans, bold, italic, false);
            buf.extend(&chars[i + 1..i + 1 + len]);
            flush(&mut buf, &mut spans, bold, italic, true);
            i += len + 2;
            continue;
        }
        if c == '*' || c == '_' {
            let run = chars[i..].iter().take_while(|&&n| n == c).count();
            let before = i.checked_sub(1).map(|p| chars[p]);
            let after = chars.get(i + run).copied();
            let inside_word =
                c == '_' && before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric);
            if !inside_word && run <= 3 {
                let rest: String = chars[i + run..].iter().collect();
                // Which styles this run toggles: two markers bold, one italic, three both.
                let wants_bold = run >= 2;
                let wants_italic = run != 2;
                let can_close = before.is_some_and(|b| !b.is_whitespace());
                let can_open = after.is_some_and(|a| !a.is_whitespace());
                let marker = |n: usize| c.to_string().repeat(n);
                let toggle_bold = wants_bold && ((bold && can_close) || (!bold && can_open && rest.contains(&marker(2))));
                let toggle_italic = wants_italic
                    && ((italic && can_close) || (!italic && can_open && rest.contains(&marker(1))));
                if (toggle_bold || !wants_bold) && (toggle_italic || !wants_italic) {
                    flush(&mut buf, &mut spans, bold, italic, false);
                    bold ^= toggle_bold;
                    italic ^= toggle_italic;
                    i += run;
                    continue;
                }
            }
            buf.extend(&chars[i..i + run]);
            i += run;
            continue;
        }
        buf.push(c);
        i += 1;
    }
    flush(&mut buf, &mut spans, bold, italic, false);
    spans
}

/// A toolbar button in Prepare mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Bold,
    Italic,
    /// `### ` in front of the line (`##` would start a new slide section in the file).
    Heading,
    Bullet,
    Numbered,
}

/// Applies `tool` to `text` with the selection `selection` (character indices, may be
/// empty: the cursor). Bold and italic wrap the selection in markers (or remove them if
/// it is already wrapped); the line tools add their prefix to every selected line (or
/// remove it if all lines have it). Returns the new selection.
pub fn apply(text: &mut String, selection: Range<usize>, tool: Tool) -> Range<usize> {
    let count = text.chars().count();
    let (a, b) = (selection.start.min(count), selection.end.min(count));
    let (a, b) = (a.min(b), a.max(b));
    let byte = |text: &str, i: usize| text.char_indices().nth(i).map_or(text.len(), |(p, _)| p);
    match tool {
        Tool::Bold | Tool::Italic => {
            let marker = if tool == Tool::Bold { "**" } else { "*" };
            let n = marker.len();
            let (start, end) = (byte(text, a), byte(text, b));
            let wrapped = text[..start].ends_with(marker)
                && text[end..].starts_with(marker)
                // `**x**` is bold, not italic inside italic.
                && (tool == Tool::Bold
                    || !(text[..start].ends_with("**") && text[end..].starts_with("**"))
                    || text[..start].ends_with("***"));
            if wrapped {
                text.replace_range(end..end + n, "");
                text.replace_range(start - n..start, "");
                a - n..b - n
            } else {
                text.insert_str(end, marker);
                text.insert_str(start, marker);
                a + n..b + n
            }
        }
        Tool::Heading | Tool::Bullet | Tool::Numbered => {
            // The lines touched by the selection.
            let start = byte(text, a);
            let end = byte(text, b);
            let first = text[..start].rfind('\n').map_or(0, |p| p + 1);
            let last = text[end..].find('\n').map_or(text.len(), |p| end + p);
            let lines: Vec<&str> = text[first..last].split('\n').collect();
            let has = |line: &str| {
                let t = line.trim_start();
                match tool {
                    Tool::Heading => heading(t).is_some(),
                    Tool::Bullet => bullet(t).is_some(),
                    _ => numbered(t).is_some(),
                }
            };
            let remove = lines.iter().all(|l| has(l));
            let mut out = Vec::with_capacity(lines.len());
            for (i, line) in lines.iter().enumerate() {
                let indent = &line[..line.len() - line.trim_start().len()];
                let t = line.trim_start();
                // The line without any heading or list prefix.
                let plain = heading(t)
                    .map(|(_, r)| r)
                    .or_else(|| bullet(t))
                    .or_else(|| numbered(t).map(|(_, r)| r))
                    .unwrap_or(t);
                out.push(if remove {
                    format!("{indent}{plain}")
                } else {
                    match tool {
                        Tool::Heading => format!("### {plain}"),
                        Tool::Bullet => format!("{indent}- {plain}"),
                        _ => format!("{indent}{}. {plain}", i + 1),
                    }
                });
            }
            let single_line = lines.len() == 1;
            let new = out.join("\n");
            let first_char = text[..first].chars().count();
            let new_len = new.chars().count();
            text.replace_range(first..last, &new);
            if a == b && single_line {
                // A cursor: keep it at the end of its line.
                let end = first_char + new_len;
                end..end
            } else {
                first_char..first_char + new_len
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str, bold: bool, italic: bool) -> Span {
        Span {
            text: text.to_owned(),
            bold,
            italic,
            code: false,
        }
    }

    #[test]
    fn inline_styles() {
        assert_eq!(
            inline("a **bold** and *it* end"),
            vec![
                span("a ", false, false),
                span("bold", true, false),
                span(" and ", false, false),
                span("it", false, true),
                span(" end", false, false)
            ]
        );
        assert_eq!(inline("__b__ _i_"), vec![span("b", true, false), span(" ", false, false), span("i", false, true)]);
        assert_eq!(inline("***both***"), vec![span("both", true, true)]);
        assert_eq!(inline("**bold *both* bold**")[1], span("both", true, true));
        let code = inline("run `x * y` now");
        assert_eq!(code[1].text, "x * y");
        assert!(code[1].code);
    }

    #[test]
    fn inline_text_that_is_not_styled() {
        assert_eq!(inline("5 * 3 * 2"), vec![span("5 * 3 * 2", false, false)]);
        assert_eq!(inline("snake_case_name"), vec![span("snake_case_name", false, false)]);
        assert_eq!(inline("unclosed **bold"), vec![span("unclosed **bold", false, false)]);
        assert_eq!(inline(r"\*not\* italic"), vec![span("*not* italic", false, false)]);
        assert_eq!(inline("a ` b"), vec![span("a ` b", false, false)]);
        assert_eq!(inline(""), vec![]);
    }

    #[test]
    fn blocks() {
        let text = "# Title\nplain **b**\n\n- one\n  - nested\n    more\n3) three\n> quoted\n---\n### small\n```\n# not a heading\n```\n5 * 3";
        let kinds: Vec<Kind> = parse(text).into_iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Heading(1),
                Kind::Text { indent: 0 },
                Kind::Blank,
                Kind::Bullet { depth: 0 },
                Kind::Bullet { depth: 1 },
                Kind::Text { indent: 2 },
                Kind::Numbered {
                    depth: 0,
                    number: "3".into()
                },
                Kind::Quote,
                Kind::Rule,
                Kind::Heading(3),
                Kind::Code,
                Kind::Text { indent: 0 },
            ]
        );
        let blocks = parse(text);
        assert_eq!(blocks[0].spans, vec![span("Title", false, false)]);
        assert_eq!(blocks[1].spans[1], span("b", true, false));
        assert_eq!(blocks[4].spans, vec![span("nested", false, false)]);
        assert_eq!(blocks[10].spans[0].text, "# not a heading");
        assert_eq!(blocks[11].spans, vec![span("5 * 3", false, false)], "not a bullet or rule");
        assert_eq!(parse("#hashtag")[0].kind, Kind::Text { indent: 0 });
    }

    #[test]
    fn bold_and_italic_buttons() {
        let mut t = String::from("say hello now");
        let sel = apply(&mut t, 4..9, Tool::Bold);
        assert_eq!(t, "say **hello** now");
        assert_eq!(sel, 6..11);
        let sel = apply(&mut t, sel, Tool::Bold);
        assert_eq!((t.as_str(), sel), ("say hello now", 4..9), "pressed again: removed");
        // A cursor: markers around it, cursor in between.
        let mut t = String::from("ab");
        assert_eq!(apply(&mut t, 1..1, Tool::Italic), 2..2);
        assert_eq!(t, "a**b");
        // Italic inside bold isn't mistaken for wrapped.
        let mut t = String::from("**x**");
        apply(&mut t, 2..3, Tool::Italic);
        assert_eq!(t, "***x***");
        apply(&mut t, 3..4, Tool::Italic);
        assert_eq!(t, "**x**");
        // Non-ASCII text: character, not byte, positions.
        let mut t = String::from("Größe ändern");
        apply(&mut t, 6..12, Tool::Bold);
        assert_eq!(t, "Größe **ändern**");
    }

    #[test]
    fn line_buttons() {
        let mut t = String::from("intro\none\ntwo\nend");
        let sel = apply(&mut t, 7..11, Tool::Bullet); // "ne\ntw"
        assert_eq!(t, "intro\n- one\n- two\nend");
        assert_eq!(sel, 6..17);
        apply(&mut t, sel, Tool::Bullet);
        assert_eq!(t, "intro\none\ntwo\nend", "pressed again: removed");
        apply(&mut t, 6..13, Tool::Numbered);
        assert_eq!(t, "intro\n1. one\n2. two\nend");
        apply(&mut t, 7..7, Tool::Bullet); // numbered → bullet
        assert_eq!(t, "intro\n- one\n2. two\nend");
        let sel = apply(&mut t, 0..0, Tool::Heading);
        assert_eq!(t, "### intro\n- one\n2. two\nend");
        assert_eq!(sel, 9..9, "cursor at the end of the line");
        let mut t = String::from("  indented");
        apply(&mut t, 3..3, Tool::Bullet);
        assert_eq!(t, "  - indented");
        let mut t = String::new();
        assert_eq!(apply(&mut t, 0..0, Tool::Bullet), 2..2);
        assert_eq!(t, "- ");
    }
}
