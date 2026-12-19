//! Commands and file changes as the user reads them.

use std::fmt::Write;

use serde_json::Value;
use similar::{ChangeTag, TextDiff};

/// Lines that differ only in how they end are the same. A file on Windows mostly ends them in
/// another way than an agent writes them.
pub fn diff(old: &str, new: &str) -> Vec<String> {
    let [old, new] = [old, new].map(|text| text.replace("\r\n", "\n"));
    let diff = TextDiff::from_lines(&old, &new);
    let mut lines = Vec::new();
    for op in diff.grouped_ops(3).iter().flatten() {
        for change in diff.iter_changes(op) {
            let mark = match change.tag() {
                ChangeTag::Delete => '-',
                ChangeTag::Insert => '+',
                ChangeTag::Equal => ' ',
            };
            lines.push(format!("{mark}{}", change.value().trim_end_matches('\n')));
        }
    }
    lines
}

/// The lines of a unified diff without its file names and positions.
pub fn patch(text: &str) -> Vec<String> {
    let body = match text.find("@@") {
        Some(at) if at == 0 || text[..at].ends_with('\n') => &text[at..],
        _ => text,
    };
    body.lines()
        .filter(|line| line.starts_with(['+', '-', ' ']))
        .map(str::to_owned)
        .collect()
}

pub fn marked(mark: char, text: &str) -> Vec<String> {
    text.lines().map(|line| format!("{mark}{line}")).collect()
}

/// A change to one file, its name first.
pub fn change(title: &str, lines: &[String]) -> String {
    let mut text = title.to_owned();
    for line in lines {
        text.push('\n');
        text.push_str(line);
    }
    text
}

pub fn json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// Characters that would hide or reorder the rest of the text are written out.
pub fn visible(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    // The end of a line on Windows hides nothing.
    for c in text.replace("\r\n", "\n").chars() {
        let hides = (c.is_control() && c != '\n' && c != '\t')
            || matches!(c,
                '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}');
        if hides {
            let _ = write!(shown, "\\u{{{:x}}}", c as u32);
        } else {
            shown.push(c);
        }
    }
    shown
}

/// Everything on one line, cut where no window is wide enough for more.
pub fn line(text: &str) -> String {
    const LONGEST: usize = 500;
    let mut line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((end, _)) = line.char_indices().nth(LONGEST) {
        line.truncate(end);
        line.push('…');
    }
    visible(&line)
}

/// The first line of a reason, if there is one.
pub fn reason(text: Option<&str>) -> Option<String> {
    let line = text?.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(visible(line))
}
