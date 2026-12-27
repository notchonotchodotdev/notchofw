//! A text field's editing (spec §10.5) for the hosts that draw their own fields (Windows; the Mac
//! and Linux use the system's): its text, the caret and the selection, the IME's composition, and
//! where the caret goes for a click. It moves and deletes a grapheme cluster at a time (UAX #29),
//! so an emoji, a flag or a letter with its accents is one step; Ctrl+arrows go a word at a time
//! (`word_starts`); a double-click selects a word, and a drag after it goes a word at a time
//! (`Edit::SelectWord`). It keeps how far the text moved to keep the caret in view (`scroll`). Indices
//! are byte offsets.

use std::ops::Range;

use icu_properties::props::{
    ExtendedPictographic, GraphemeClusterBreak as Gcb, Ideographic, IndicConjunctBreak as Incb,
};
use icu_properties::{CodePointMapData, CodePointSetData};

/// What the user does to a text field.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Typed or pasted text, or an IME's result, in place of the selection.
    Insert(String),
    /// Backspace: the selection, else the cluster before the caret.
    Backspace,
    /// Delete: the selection, else the cluster after the caret.
    Delete,
    /// Ctrl+Backspace and Ctrl+Delete: the selection, else to the word start before or after the
    /// caret.
    WordBackspace,
    WordDelete,
    /// Ctrl+X: the selection, once copied; nothing without one.
    Cut,
    /// Ctrl+V: the clipboard's text in place of the selection, on one line: its line breaks and
    /// other control characters dropped.
    Paste(String),
    /// The arrows, Home and End move the caret, or extend the selection with Shift (`select`).
    Left {
        select: bool,
    },
    Right {
        select: bool,
    },
    Home {
        select: bool,
    },
    End {
        select: bool,
    },
    /// Ctrl+Left and Ctrl+Right: to the word start before or after the caret.
    WordLeft {
        select: bool,
    },
    WordRight {
        select: bool,
    },
    SelectAll,
    /// A click put the caret at `index` (a cluster's edge, as `index_at` gives), or extended the
    /// selection to it with Shift; after `SelectWord`, a drag extends it a word at a time.
    Place {
        index: usize,
        select: bool,
    },
    /// A double-click on the cluster at `index` (as `cluster_at` gives) selects its word, the
    /// spaces after it included, as Ctrl+Shift+Right would from its start.
    SelectWord {
        index: usize,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextEdit {
    text: String,
    caret: usize,
    /// The selection's other end; the caret's own place when nothing is selected.
    anchor: usize,
    /// The IME's composition, shown in place of the selection until it ends.
    preedit: String,
    /// How far the text moved along the field to keep the caret in view, in points.
    scroll: f64,
    /// The word a double-click selected, while a drag may extend from it.
    word: Option<Range<usize>>,
}

impl TextEdit {
    /// `text` with the caret at its end.
    pub fn new(text: String) -> Self {
        let end = text.len();
        Self {
            text,
            caret: end,
            anchor: end,
            preedit: String::new(),
            scroll: 0.0,
            word: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The selected text's range; empty at the caret when nothing is.
    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    /// The selected text, what Ctrl+C copies.
    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    /// How far the text moves along a field `field` points wide to show the caret, `caret` points
    /// into a line `line` wide: no further than it must since last time, and never so far that
    /// space is left after the text.
    pub fn scroll(&mut self, caret: f64, line: f64, field: f64) -> f64 {
        let field = field.max(0.0);
        self.scroll = self
            .scroll
            .clamp(caret - field, caret)
            .clamp(0.0, (line - field).max(0.0));
        self.scroll
    }

    /// How far the text moved, as `scroll` last said.
    pub fn scrolled(&self) -> f64 {
        self.scroll
    }

    /// The plugin drew the field with `text`: the same text keeps the caret, another puts it at
    /// its end.
    pub fn redrawn(&mut self, text: &str) {
        if text != self.text {
            *self = Self::new(text.to_owned());
        }
    }

    /// Applies `edit`, ending a composition; whether the text changed.
    pub fn apply(&mut self, edit: Edit) -> bool {
        self.preedit.clear();
        let word = self.word.take();
        if let (
            Edit::Place {
                index,
                select: true,
            },
            Some(word),
        ) = (&edit, word)
        {
            return self.extend_by_word(*index, word);
        }
        let selection = self.selection();
        let selected = !selection.is_empty();
        match edit {
            Edit::Insert(text) => self.replace(selection, &text),
            Edit::Paste(text) => {
                let line: String = text
                    .chars()
                    .filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}'))
                    .collect();
                self.replace(selection, &line)
            }
            Edit::Backspace | Edit::Delete | Edit::WordBackspace | Edit::WordDelete | Edit::Cut
                if selected =>
            {
                self.replace(selection, "")
            }
            Edit::Cut => false,
            Edit::Backspace => self.replace(self.before(self.caret)..self.caret, ""),
            Edit::Delete => self.replace(self.caret..self.after(self.caret), ""),
            Edit::WordBackspace => self.replace(self.word_before()..self.caret, ""),
            Edit::WordDelete => self.replace(self.caret..self.word_after(), ""),
            Edit::WordLeft { select } => self.go(self.word_before(), select),
            Edit::WordRight { select } => self.go(self.word_after(), select),
            // Without Shift an arrow ends the selection at its side.
            Edit::Left { select: false } if selected => self.go(selection.start, false),
            Edit::Right { select: false } if selected => self.go(selection.end, false),
            Edit::Left { select } => self.go(self.before(self.caret), select),
            Edit::Right { select } => self.go(self.after(self.caret), select),
            Edit::Home { select } => self.go(0, select),
            Edit::End { select } => self.go(self.text.len(), select),
            Edit::SelectAll => {
                self.anchor = 0;
                self.go(self.text.len(), true)
            }
            Edit::Place { index, select } => self.go(self.cluster_edge(index), select),
            Edit::SelectWord { index } => {
                let word = self.word_at(index);
                self.anchor = word.start;
                self.caret = word.end;
                self.word = Some(word);
                false
            }
        }
    }

    /// A drag after a double-click on `word` to `index`: from the word's far end to the end of
    /// the word at `index` on its side. The text never changes.
    fn extend_by_word(&mut self, index: usize, word: Range<usize>) -> bool {
        let to = self.word_at(index);
        if to.start < word.start {
            self.anchor = word.end;
            self.caret = to.start;
        } else {
            self.anchor = word.start;
            self.caret = to.end.max(word.end);
        }
        self.word = Some(word);
        false
    }

    /// The word `index` is in: from the word start at or before it (else 0) to the next one
    /// (else the end).
    fn word_at(&self, index: usize) -> Range<usize> {
        let starts = word_starts(&self.text);
        let start = starts.iter().rev().find(|&&s| s <= index).copied();
        let end = starts.iter().find(|&&s| s > index).copied();
        start.unwrap_or(0)..end.unwrap_or(self.text.len())
    }

    /// The IME composes `preedit` in place of the selection; empty when it ends or is cancelled.
    pub fn compose(&mut self, preedit: String) {
        self.preedit = preedit;
    }

    pub fn composing(&self) -> bool {
        !self.preedit.is_empty()
    }

    /// The text as the field shows it, the composition in place of the selection, and where the
    /// caret and the selection are in it: after the composition, which shows nothing selected.
    pub fn shown(&self) -> (String, usize, Range<usize>) {
        if !self.composing() {
            return (self.text.clone(), self.caret, self.selection());
        }
        let Range { start, end } = self.selection();
        let shown = [&self.text[..start], &self.preedit, &self.text[end..]].concat();
        let caret = start + self.preedit.len();
        (shown, caret, caret..caret)
    }

    /// The cluster edge nearest `x` points along the text, given each prefix's `width`; halfway,
    /// the earlier one. Prefix widths only grow, so it searches by halves.
    pub fn index_at(&self, x: f64, width: &dyn Fn(&str) -> f64) -> usize {
        let edges = boundaries(&self.text);
        let measure = |edge: usize| width(&self.text[..edge]);
        let after = edges.partition_point(|&edge| measure(edge) < x);
        match (after.checked_sub(1), edges.get(after)) {
            (Some(before), Some(&next)) if x - measure(edges[before]) > measure(next) - x => next,
            (Some(before), _) => edges[before],
            (None, _) => 0,
        }
    }

    /// The start of the cluster `x` points along the text falls in, given each prefix's `width`:
    /// the one a double-click is on.
    pub fn cluster_at(&self, x: f64, width: &dyn Fn(&str) -> f64) -> usize {
        let edges = boundaries(&self.text);
        let within = edges.partition_point(|&edge| width(&self.text[..edge]) <= x);
        within.checked_sub(1).map_or(0, |last| edges[last])
    }

    /// Whether the text changed.
    fn replace(&mut self, range: Range<usize>, with: &str) -> bool {
        let changed = !range.is_empty() || !with.is_empty();
        self.text.replace_range(range.clone(), with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
        changed
    }

    /// The text never changes.
    fn go(&mut self, index: usize, select: bool) -> bool {
        self.caret = index;
        if !select {
            self.anchor = index;
        }
        false
    }

    /// The cluster edge before `index`, else 0.
    fn before(&self, index: usize) -> usize {
        boundaries(&self.text)
            .into_iter()
            .rev()
            .find(|&edge| edge < index)
            .unwrap_or(0)
    }

    /// The cluster edge after `index`, else the end.
    fn after(&self, index: usize) -> usize {
        boundaries(&self.text)
            .into_iter()
            .find(|&edge| edge > index)
            .unwrap_or(self.text.len())
    }

    /// The word start before the caret, else 0.
    fn word_before(&self) -> usize {
        word_starts(&self.text)
            .into_iter()
            .rev()
            .find(|&start| start < self.caret)
            .unwrap_or(0)
    }

    /// The word start after the caret, else the end.
    fn word_after(&self) -> usize {
        word_starts(&self.text)
            .into_iter()
            .find(|&start| start > self.caret)
            .unwrap_or(self.text.len())
    }

    /// `index`, or the cluster edge before it when it falls inside one or past the end.
    fn cluster_edge(&self, index: usize) -> usize {
        let edges = boundaries(&self.text);
        let after = edges.partition_point(|&edge| edge <= index);
        edges[after - 1]
    }
}

/// Where `text`'s extended grapheme clusters begin and end (UAX #29): 0, each break and its
/// length; only 0 for an empty text.
pub fn boundaries(text: &str) -> Vec<usize> {
    let gcb = CodePointMapData::<Gcb>::new();
    let incb = CodePointMapData::<Incb>::new();
    let pictographic = CodePointSetData::new::<ExtendedPictographic>();
    let mut edges = vec![0];
    let mut previous: Option<Gcb> = None;
    // Regional indicators in a row before this character (GB12, GB13).
    let mut indicators = 0;
    // An emoji then Extend*: `Some(false)`, then its ZWJ: `Some(true)` (GB11).
    let mut emoji: Option<bool> = None;
    // A consonant then [Extend Linker]*: `Some(false)`, with a Linker among them: `Some(true)` (GB9c).
    let mut conjunct: Option<bool> = None;
    for (i, c) in text.char_indices() {
        let (this, kind) = (gcb.get(c), incb.get(c));
        let joins = match previous {
            None => true,
            Some(before) => {
                let linked = conjunct == Some(true) && kind == Incb::Consonant;
                let zwj_emoji = emoji == Some(true) && pictographic.contains(c);
                let flag = before == Gcb::RegionalIndicator
                    && this == Gcb::RegionalIndicator
                    && indicators % 2 == 1;
                !breaks(before, this) || linked || zwj_emoji || flag
            }
        };
        if !joins {
            edges.push(i);
        }
        indicators = if this == Gcb::RegionalIndicator {
            indicators + 1
        } else {
            0
        };
        emoji = match (pictographic.contains(c), this, emoji) {
            (true, ..) => Some(false),
            (false, Gcb::Extend, Some(false)) => Some(false),
            (false, Gcb::ZWJ, Some(false)) => Some(true),
            _ => None,
        };
        conjunct = match (kind, conjunct) {
            (Incb::Consonant, _) => Some(false),
            (Incb::Linker, Some(_)) => Some(true),
            (Incb::Extend, Some(linked)) => Some(linked),
            _ => None,
        };
        previous = Some(this);
    }
    if !text.is_empty() {
        edges.push(text.len());
    }
    edges
}

/// What a cluster is to Ctrl+arrows.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Space,
    /// Letters, digits and `_`, one mark between two of them (`don't`, `3.14`) included.
    Word,
    /// A word of its own: an emoji, or an ideograph (no dictionary splits CJK into words).
    Alone,
    /// Punctuation and symbols: a run is a word.
    Other,
}

/// Where Ctrl+arrows stop in `text`: each word's start, a word being a run of letters and digits,
/// a run of punctuation, an emoji or an ideograph; spaces start none. A simple form of UAX #29's
/// word breaks, on grapheme clusters.
pub fn word_starts(text: &str) -> Vec<usize> {
    let ideographic = CodePointSetData::new::<Ideographic>();
    let pictographic = CodePointSetData::new::<ExtendedPictographic>();
    let edges = boundaries(text);
    let kinds: Vec<(usize, char, Kind)> = edges
        .iter()
        .filter_map(|&at| text[at..].chars().next().map(|c| (at, c)))
        .map(|(at, c)| {
            let kind = if c.is_whitespace() {
                Kind::Space
            } else if ideographic.contains(c) || pictographic.contains(c) {
                Kind::Alone
            } else if c.is_alphanumeric() || c == '_' {
                Kind::Word
            } else {
                Kind::Other
            };
            (at, c, kind)
        })
        .collect();
    // A mark between two word clusters is in the word.
    let kind = |i: usize| -> Kind {
        let (_, c, kind) = kinds[i];
        let between = i > 0
            && kinds.get(i + 1).is_some_and(|k| k.2 == Kind::Word)
            && kinds[i - 1].2 == Kind::Word;
        if kind == Kind::Other && between && matches!(c, '\'' | '\u{2019}' | '.') {
            Kind::Word
        } else {
            kind
        }
    };
    (0..kinds.len())
        .filter(|&i| {
            let this = kind(i);
            this != Kind::Space && (i == 0 || this == Kind::Alone || kind(i - 1) != this)
        })
        .map(|i| kinds[i].0)
        .collect()
}

/// Whether the pair-wise rules GB3 to GB9b and GB999 break between `before` and `this`.
fn breaks(before: Gcb, this: Gcb) -> bool {
    let control = |g| matches!(g, Gcb::Control | Gcb::CR | Gcb::LF);
    match (before, this) {
        (Gcb::CR, Gcb::LF) => false,
        _ if control(before) || control(this) => true,
        (Gcb::L, Gcb::L | Gcb::V | Gcb::LV | Gcb::LVT)
        | (Gcb::LV | Gcb::V, Gcb::V | Gcb::T)
        | (Gcb::LVT | Gcb::T, Gcb::T)
        | (_, Gcb::Extend | Gcb::ZWJ | Gcb::SpacingMark)
        | (Gcb::Prepend, _) => false,
        _ => true,
    }
}
