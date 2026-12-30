//! The license texts shown inside the app, taken from the files at the repository root. Only the
//! few Markdown constructs those files use are understood.

#[derive(Clone, Copy, PartialEq)]
pub enum Document {
    License,
    Notices,
}

#[derive(Debug, PartialEq)]
pub enum Block {
    Heading(String),
    Paragraph(String),
    /// Text whose line breaks matter.
    Literal(String),
}

pub fn blocks(document: Document) -> Vec<Block> {
    match document {
        // Plain text: its hard wrapped paragraphs follow the width of the window.
        Document::License => parse(include_str!("../../../LICENSE")),
        Document::Notices => parse(include_str!("../../../THIRD-PARTY-NOTICES.md")),
    }
}

/// `#` headings, `-` list items, fenced blocks and paragraphs.
fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut paragraph = String::new();
    let mut fence: Option<Vec<&str>> = None;
    let flush = |paragraph: &mut String, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(inline(&std::mem::take(paragraph))));
        }
    };
    for line in text.lines() {
        if line.starts_with("```") {
            match fence.take() {
                Some(lines) => blocks.push(Block::Literal(lines.join("\n"))),
                None => {
                    flush(&mut paragraph, &mut blocks);
                    fence = Some(Vec::new());
                }
            }
        } else if let Some(lines) = &mut fence {
            lines.push(line);
        } else if line.starts_with('#') {
            flush(&mut paragraph, &mut blocks);
            let title = line.trim_start_matches('#').trim();
            blocks.push(Block::Heading(inline(title)));
        } else if let Some(item) = line.strip_prefix("- ") {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Paragraph(format!("\u{2022} {}", inline(item))));
        } else if line.trim().is_empty() {
            flush(&mut paragraph, &mut blocks);
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(line.trim());
        }
    }
    flush(&mut paragraph, &mut blocks);
    if let Some(lines) = fence {
        blocks.push(Block::Literal(lines.join("\n")));
    }
    blocks
}

/// Drops backticks and keeps only the text of `[text](address)`.
fn inline(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let link = rest[open..].find("](").and_then(|middle| {
            let end = rest[open + middle..].find(')')?;
            Some((open + middle, open + middle + end))
        });
        let Some((middle, end)) = link else { break };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..middle]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.replace('`', "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn heading(text: &str) -> Block {
        Block::Heading(text.into())
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(text.into())
    }

    #[test]
    fn the_constructs_in_use() {
        let text = "# Title\r\n\r\n`a` and [b](https://x/y), [c](z).\nsame paragraph\n\n\
                    - one: `x`\n- two\n\n## Next\n```text\n  ``kept'' [1]\n\n# too\n```\nend";
        assert_eq!(
            parse(text),
            [
                heading("Title"),
                paragraph("a and b, c. same paragraph"),
                paragraph("\u{2022} one: x"),
                paragraph("\u{2022} two"),
                heading("Next"),
                Block::Literal("  ``kept'' [1]\n\n# too".into()),
                paragraph("end"),
            ]
        );
    }

    #[test]
    fn a_bracket_that_is_no_link_stays() {
        assert_eq!(inline("see [1] and [x"), "see [1] and [x");
    }

    #[test]
    fn the_embedded_texts_show_no_markdown() {
        assert_eq!(blocks(Document::License)[0], paragraph("MIT License"));
        let notices = blocks(Document::Notices);
        assert_eq!(notices[0], heading("Third-party notices"));
        for block in &notices {
            if let Block::Heading(text) | Block::Paragraph(text) = block {
                assert!(
                    !text.contains('`') && !text.contains("](") && !text.starts_with('#'),
                    "{text}"
                );
            }
        }
        assert!(notices.iter().any(|b| matches!(b, Block::Literal(_))));
    }
}
