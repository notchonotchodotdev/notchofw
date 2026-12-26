//! A text field's editing (spec §10.5) for the hosts that draw their own fields (Windows; the Mac
//! and Linux use the system's): its text, the caret and the selection, the IME's composition, and
//! where the caret goes for a click. It moves and deletes a grapheme cluster at a time (UAX #29),
//! so an emoji, a flag or a letter with its accents is one step. Indices are byte offsets.

use std::ops::Range;

use icu_properties::props::{
    ExtendedPictographic, GraphemeClusterBreak as Gcb, IndicConjunctBreak as Incb,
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
    SelectAll,
    /// A click put the caret at `index` (a cluster's edge, as `index_at` gives), or extended the
    /// selection to it with Shift.
    Place {
        index: usize,
        select: bool,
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
        let selection = self.selection();
        let selected = !selection.is_empty();
        match edit {
            Edit::Insert(text) => self.replace(selection, &text),
            Edit::Backspace | Edit::Delete if selected => self.replace(selection, ""),
            Edit::Backspace => self.replace(self.before(self.caret)..self.caret, ""),
            Edit::Delete => self.replace(self.caret..self.after(self.caret), ""),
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
        }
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

    /// The cluster edge nearest `x` points along the text, given each prefix's `width`.
    pub fn index_at(&self, x: f64, width: &dyn Fn(&str) -> f64) -> usize {
        boundaries(&self.text)
            .into_iter()
            .map(|edge| (edge, (width(&self.text[..edge]) - x).abs()))
            .fold((0, f64::INFINITY), |best, next| {
                if next.1 < best.1 { next } else { best }
            })
            .0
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

    /// `index`, or the cluster edge before it when it falls inside one or past the end.
    fn cluster_edge(&self, index: usize) -> usize {
        let edges = boundaries(&self.text);
        if edges.contains(&index) {
            index
        } else {
            self.before(index)
        }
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
