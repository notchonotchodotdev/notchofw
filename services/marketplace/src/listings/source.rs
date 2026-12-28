//! What reviewers read of a package's code (NOT-532): `index.js` pretty-printed a statement a
//! line, and the line diff from the last approved version's. A reviewer's view, not a parser:
//! strings and comments are kept whole, but a regular expression holding a quote or a brace can
//! put the lines off, which only changes how the diff reads.

/// Unchanged lines kept around each change.
const CONTEXT: usize = 3;
/// The most a diff holds; past it, it is cut.
const MAX_DIFF: usize = 256 * 1024;
/// The largest table the line diff fills; past it, every changed line is removed then added.
const MAX_CELLS: usize = 4_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Code,
    Text(char),
    LineComment,
    /// From where in the line, so `/*/` doesn't end it.
    BlockComment(usize),
}

/// `code` with a line break after each `{`, `}` and top-level `;`, indented two spaces a brace
/// deep; the code's own line breaks stay, its indentation doesn't.
#[must_use]
pub fn pretty_code(code: &str) -> String {
    let chars: Vec<char> = code.chars().collect();
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    let (mut depth, mut parens) = (0_usize, 0_usize);
    // The parentheses open outside each brace, so a callback's statements still break.
    let mut outer: Vec<usize> = Vec::new();
    let mut mode = Mode::Code;
    let end = |line: &mut String, lines: &mut Vec<String>, depth: usize| {
        let text = line.trim();
        if !text.is_empty() {
            lines.push(format!("{}{text}", "  ".repeat(depth)));
        }
        line.clear();
    };
    let mut at = 0;
    while let Some(&c) = chars.get(at) {
        let next = chars.get(at + 1).copied();
        at += 1;
        if c == '\n' || c == '\r' {
            if mode == Mode::LineComment {
                mode = Mode::Code;
            }
            if mode == Mode::Code {
                end(&mut line, &mut lines, depth);
                continue;
            }
        }
        line.push(c);
        match mode {
            Mode::Text(_) if c == '\\' => {
                line.extend(next);
                at += 1;
            }
            Mode::Text(quote) if c == quote => mode = Mode::Code,
            Mode::BlockComment(from) if line.len() >= from + 2 && line.ends_with("*/") => {
                mode = Mode::Code;
            }
            Mode::Code => match c {
                '"' | '\'' | '`' => mode = Mode::Text(c),
                '/' if next == Some('/') => mode = Mode::LineComment,
                '/' if next == Some('*') => {
                    line.push('*');
                    at += 1;
                    mode = Mode::BlockComment(line.len());
                }
                '(' => parens += 1,
                ')' => parens = parens.saturating_sub(1),
                ';' if parens == 0 => end(&mut line, &mut lines, depth),
                '{' => {
                    end(&mut line, &mut lines, depth);
                    depth += 1;
                    outer.push(parens);
                    parens = 0;
                }
                '}' => {
                    line.pop();
                    end(&mut line, &mut lines, depth);
                    depth = depth.saturating_sub(1);
                    parens = outer.pop().unwrap_or_default();
                    line.push('}');
                    if !matches!(next, Some(';' | ',' | ')')) {
                        end(&mut line, &mut lines, depth);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    end(&mut line, &mut lines, depth);
    lines.join("\n")
}

/// The line diff from `old`'s code to `new`'s, both pretty-printed: `  ` an unchanged line, `- `
/// one removed, `+ ` one added, and runs of unchanged lines folded to [`CONTEXT`] lines beside
/// each change. Cut at 256 KiB.
#[must_use]
pub fn code_diff(old: &str, new: &str) -> String {
    let (old, new) = (pretty_code(old), pretty_code(new));
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let mut out = render(&edits(&old, &new));
    if out.len() > MAX_DIFF {
        let mut cut = MAX_DIFF;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
        out.push_str(&format!("\n… cut at {MAX_DIFF} bytes"));
    }
    out
}

/// One line of a diff: ' ' kept, '-' removed, '+' added.
type Edit<'a> = (char, &'a str);

/// The edits from `old` to `new`: their common start and end kept, and between them the longest
/// common subsequence of lines, removals before additions.
fn edits<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Edit<'a>> {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let end = old[start..]
        .iter()
        .rev()
        .zip(new[start..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (a, b) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut edits: Vec<Edit<'a>> = old[..start].iter().map(|l| (' ', *l)).collect();
    if a.len() * b.len() > MAX_CELLS {
        edits.extend(a.iter().map(|l| ('-', *l)));
        edits.extend(b.iter().map(|l| ('+', *l)));
    } else {
        // `longest[i][j]`: the longest common subsequence of `a[i..]` and `b[j..]`.
        let width = b.len() + 1;
        let mut longest = vec![0_u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                longest[i * width + j] = if a[i] == b[j] {
                    longest[(i + 1) * width + j + 1] + 1
                } else {
                    longest[(i + 1) * width + j].max(longest[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() || j < b.len() {
            if i < a.len() && j < b.len() && a[i] == b[j] {
                edits.push((' ', a[i]));
                (i, j) = (i + 1, j + 1);
            } else if j == b.len()
                || (i < a.len() && longest[(i + 1) * width + j] >= longest[i * width + j + 1])
            {
                edits.push(('-', a[i]));
                i += 1;
            } else {
                edits.push(('+', b[j]));
                j += 1;
            }
        }
    }
    edits.extend(old[old.len() - end..].iter().map(|l| (' ', *l)));
    edits
}

/// The edits as text, each run of kept lines folded but for [`CONTEXT`] lines next to a change.
fn render(edits: &[Edit<'_>]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut at = 0;
    while at < edits.len() {
        let run = edits[at..]
            .iter()
            .take_while(|(tag, _)| *tag == ' ')
            .count();
        if run == 0 {
            let (tag, line) = edits[at];
            out.push(format!("{tag} {line}"));
            at += 1;
            continue;
        }
        let head = if at == 0 { 0 } else { CONTEXT };
        let tail = if at + run == edits.len() { 0 } else { CONTEXT };
        let kept = &edits[at..at + run];
        if run > head + tail + 1 {
            out.extend(kept[..head].iter().map(|(_, l)| format!("  {l}")));
            out.push(format!("… {} unchanged lines", run - head - tail));
            out.extend(kept[run - tail..].iter().map(|(_, l)| format!("  {l}")));
        } else {
            out.extend(kept.iter().map(|(_, l)| format!("  {l}")));
        }
        at += run;
    }
    out.join("\n")
}
