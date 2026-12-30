//! Terminal and JSON views of the same record.

use crate::{DiagSpan, Diagnostic, SourceMap};
use std::fmt::Write;

const TAB: &str = "    ";

/// Renders one diagnostic. Source lines are omitted when `sources` lacks the file.
pub fn render_human(diagnostic: &Diagnostic, sources: &SourceMap) -> String {
    let mut out = String::new();
    let _ = write!(out, "{}[{}]", diagnostic.severity.as_str(), diagnostic.code);
    if let Some(primary) = &diagnostic.primary {
        let _ = write!(out, " {}:{}:{}", printable(&primary.file), primary.line, primary.column);
    }
    out.push('\n');
    if let Some(primary) = &diagnostic.primary {
        excerpt(&mut out, primary, sources);
    }
    let _ = writeln!(out, "{}", printable(&diagnostic.message));
    for span in &diagnostic.related {
        // A span on the primary's line is already on screen.
        let visible =
            diagnostic.primary.as_ref().is_some_and(|p| p.file == span.file && p.line == span.line);
        if !visible {
            let _ = writeln!(
                out,
                "See: {}:{}:{} {}",
                printable(&span.file),
                span.line,
                span.column,
                printable(&span.label)
            );
        }
    }
    for (index, fix) in diagnostic.fixes.iter().enumerate() {
        let lead = if index == 0 { "Help: " } else { "      " };
        let _ = writeln!(out, "{lead}{}", printable(&fix.title));
    }
    let _ = writeln!(out, "Guide: omen guide {}", diagnostic.guide);
    out
}

/// Renders a list separated by blank lines.
pub fn render_human_all(diagnostics: &[Diagnostic], sources: &SourceMap) -> String {
    diagnostics.iter().map(|d| render_human(d, sources)).collect::<Vec<_>>().join("\n")
}

/// Compact JSON object conforming to `Diagnostic.schema.json`.
pub fn render_json(diagnostic: &Diagnostic) -> String {
    serde_json::to_string(diagnostic).expect("diagnostics contain only strings and integers")
}

fn excerpt(out: &mut String, primary: &DiagSpan, sources: &SourceMap) {
    let Some(file) = sources.get(&primary.file) else { return };
    let Some(line) = file.lines.line_span(&file.text, primary.line) else { return };
    let text = &file.text;
    let clamp = |offset: usize| {
        let mut offset = offset.clamp(line.start, line.end);
        while !text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    };
    let (start, end) = (clamp(primary.start), clamp(primary.end));
    let lead = printable(&text[line.start..start]);
    let marked = printable(&text[start..end]);
    let number = primary.line.to_string();
    let gutter = " ".repeat(number.len());
    let _ = writeln!(out, "{number} | {}", printable(&text[line.start..line.end]).trim_end());
    let carets = "^".repeat(marked.chars().count().max(1));
    let more = if primary.end > line.end + 1 { "..." } else { "" };
    let label = printable(&primary.label);
    let _ = writeln!(
        out,
        "{}",
        format!("{gutter} | {}{carets}{more} {label}", " ".repeat(lead.chars().count())).trim_end()
    );
}

/// Expands tabs and neutralizes control characters that could drive a terminal.
fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push_str(TAB),
            '\n' => out.push('\n'),
            c if c.is_control() => out.push('\u{FFFD}'),
            c => out.push(c),
        }
    }
    out
}
