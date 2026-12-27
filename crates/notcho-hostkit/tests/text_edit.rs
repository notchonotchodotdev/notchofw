//! A text field's editing on the hosts that draw their own (spec §10.5): grapheme clusters
//! (UAX #29), the caret, the selection, the IME's composition and where a click puts the caret.

use notcho_hostkit::text_edit::{Edit, TextEdit, boundaries, word_starts};

/// `text` with the caret at `caret` and the selection's other end at `anchor`.
fn at(text: &str, anchor: usize, caret: usize) -> TextEdit {
    let mut edit = TextEdit::new(text.to_owned());
    edit.apply(Edit::Place {
        index: anchor,
        select: false,
    });
    edit.apply(Edit::Place {
        index: caret,
        select: true,
    });
    edit
}

fn state(edit: &TextEdit) -> (&str, usize, std::ops::Range<usize>) {
    (edit.text(), edit.caret(), edit.selection())
}

mod clusters {
    use super::*;

    #[test]
    fn an_empty_text_has_only_its_start() {
        assert_eq!(boundaries(""), [0]);
    }

    #[test]
    fn each_ascii_character_is_one() {
        assert_eq!(boundaries("abc"), [0, 1, 2, 3]);
    }

    #[test]
    fn cr_lf_is_one_and_other_controls_stand_alone() {
        assert_eq!(boundaries("a\r\nb"), [0, 1, 3, 4]);
        assert_eq!(boundaries("\n\r"), [0, 1, 2]);
        assert_eq!(
            boundaries("\r\u{301}"),
            [0, 1, 3],
            "nothing extends a control"
        );
        assert_eq!(boundaries("a\u{7}"), [0, 1, 2]);
    }

    #[test]
    fn a_letter_keeps_its_accents() {
        assert_eq!(boundaries("e\u{301}\u{327}x"), [0, 5, 6]);
    }

    #[test]
    fn hangul_jamo_make_syllables() {
        // L V T, LV T, LVT T, L L V: one each.
        assert_eq!(boundaries("\u{1100}\u{1161}\u{11A8}"), [0, 9]);
        assert_eq!(boundaries("\u{AC00}\u{11A8}"), [0, 6]);
        assert_eq!(boundaries("\u{AC01}\u{11A8}"), [0, 6]);
        assert_eq!(boundaries("\u{1100}\u{1100}\u{1161}"), [0, 9]);
        assert_eq!(boundaries("\u{1100}\u{AC01}"), [0, 6], "L LVT");
        assert_eq!(boundaries("\u{1161}\u{1161}\u{11A8}"), [0, 9], "V V T");
        // T then V, and LVT then V, break.
        assert_eq!(boundaries("\u{11A8}\u{1161}"), [0, 3, 6]);
        assert_eq!(boundaries("\u{AC01}\u{1161}"), [0, 3, 6]);
        assert_eq!(boundaries("\u{AC00}\u{1100}"), [0, 3, 6], "LV L");
    }

    #[test]
    fn a_spacing_mark_and_a_prepend_join() {
        assert_eq!(boundaries("\u{0915}\u{093F}"), [0, 6]);
        assert_eq!(boundaries("\u{0600}1a"), [0, 3, 4]);
    }

    #[test]
    fn an_emoji_keeps_its_modifier_and_zwj_sequence() {
        assert_eq!(boundaries("👍🏽"), [0, 8]);
        assert_eq!(boundaries("👩‍💻a"), [0, 11, 12]);
        assert_eq!(boundaries("👩🏽‍💻"), [0, 15]);
    }

    #[test]
    fn a_zwj_joins_only_after_an_emoji() {
        assert_eq!(boundaries("a\u{200D}💻"), [0, 4, 8]);
        // An emoji, a letter, a ZWJ: the next emoji stands alone.
        assert_eq!(boundaries("👩a\u{200D}💻"), [0, 4, 8, 12]);
        assert_eq!(boundaries("👩\u{200D}a"), [0, 7, 8]);
    }

    #[test]
    fn regional_indicators_pair_into_flags() {
        assert_eq!(boundaries("🇫🇷🇩🇪"), [0, 8, 16]);
        assert_eq!(boundaries("🇫🇷🇩"), [0, 8, 12]);
        assert_eq!(boundaries("a🇫🇷"), [0, 1, 9]);
        assert_eq!(
            boundaries("🇫a"),
            [0, 4, 5],
            "a lone indicator, then a letter"
        );
        assert_eq!(
            boundaries("🇫a"),
            [0, 4, 5],
            "a lone indicator, then a letter"
        );
    }

    #[test]
    fn an_indic_conjunct_is_one() {
        // KA VIRAMA SSA, and with a ZWJ (InCB=Extend) after the virama.
        assert_eq!(boundaries("\u{0915}\u{094D}\u{0937}"), [0, 9]);
        assert_eq!(boundaries("\u{0915}\u{094D}\u{200D}\u{0937}"), [0, 12]);
        assert_eq!(
            boundaries("\u{0915}\u{0301}\u{094D}\u{0937}"),
            [0, 11],
            "an Extend before the linker"
        );
    }

    #[test]
    fn a_conjunct_needs_a_consonant_then_a_linker() {
        // Without the virama, two consonants.
        assert_eq!(boundaries("\u{0915}\u{0937}"), [0, 3, 6]);
        // A vowel sign (InCB=Extend, no linker), then a consonant.
        assert_eq!(boundaries("\u{0915}\u{0301}\u{0937}"), [0, 5, 8]);
        // A virama with no consonant before it.
        assert_eq!(boundaries("a\u{094D}\u{0937}"), [0, 4, 7]);
        // The linked consonant, then a letter.
        assert_eq!(boundaries("\u{0915}\u{094D}a"), [0, 6, 7]);
        // A letter breaks the run before the virama.
        assert_eq!(boundaries("\u{0915}a\u{094D}\u{0937}"), [0, 3, 7, 10]);
    }
}

mod editing {
    use super::*;

    #[test]
    fn starts_with_the_caret_at_the_end() {
        let edit = TextEdit::new("héllo".into());
        assert_eq!(state(&edit), ("héllo", 6, 6..6));
        assert!(!edit.composing());
    }

    #[test]
    fn types_at_the_caret() {
        let mut edit = at("ac", 1, 1);
        assert!(edit.apply(Edit::Insert("b".into())));
        assert_eq!(state(&edit), ("abc", 2, 2..2));
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut edit = at("abcd", 3, 1);
        assert_eq!(edit.selection(), 1..3);
        assert!(edit.apply(Edit::Insert("XY".into())));
        assert_eq!(state(&edit), ("aXYd", 3, 3..3));
    }

    #[test]
    fn inserting_nothing_changes_nothing_unless_something_is_selected() {
        let mut edit = at("ab", 1, 1);
        assert!(!edit.apply(Edit::Insert(String::new())));
        assert_eq!(state(&edit), ("ab", 1, 1..1));
        let mut edit = at("ab", 0, 1);
        assert!(edit.apply(Edit::Insert(String::new())));
        assert_eq!(state(&edit), ("b", 0, 0..0));
    }

    #[test]
    fn backspace_erases_the_cluster_before_the_caret() {
        let mut edit = TextEdit::new("a👩‍💻".into());
        assert!(edit.apply(Edit::Backspace));
        assert_eq!(state(&edit), ("a", 1, 1..1));
        let mut edit = at("ab", 1, 1);
        assert!(edit.apply(Edit::Backspace));
        assert_eq!(state(&edit), ("b", 0, 0..0));
    }

    #[test]
    fn backspace_at_the_start_changes_nothing() {
        let mut edit = at("ab", 0, 0);
        assert!(!edit.apply(Edit::Backspace));
        assert_eq!(state(&edit), ("ab", 0, 0..0));
        assert!(!TextEdit::default().apply(Edit::Backspace));
    }

    #[test]
    fn delete_erases_the_cluster_after_the_caret() {
        let mut edit = at("e\u{301}x", 0, 0);
        assert!(edit.apply(Edit::Delete));
        assert_eq!(state(&edit), ("x", 0, 0..0));
    }

    #[test]
    fn delete_at_the_end_changes_nothing() {
        let mut edit = TextEdit::new("ab".into());
        assert!(!edit.apply(Edit::Delete));
        assert_eq!(state(&edit), ("ab", 2, 2..2));
    }

    #[test]
    fn backspace_and_delete_erase_the_selection() {
        for key in [Edit::Backspace, Edit::Delete] {
            let mut edit = at("abcd", 1, 3);
            assert!(edit.apply(key));
            assert_eq!(state(&edit), ("ad", 1, 1..1));
        }
    }

    #[test]
    fn the_arrows_move_a_cluster_at_a_time_and_stop_at_the_ends() {
        let mut edit = TextEdit::new("a🇫🇷".into());
        assert!(!edit.apply(Edit::Left { select: false }));
        assert_eq!(state(&edit), ("a🇫🇷", 1, 1..1));
        edit.apply(Edit::Left { select: false });
        edit.apply(Edit::Left { select: false });
        assert_eq!(edit.caret(), 0);
        edit.apply(Edit::Right { select: false });
        edit.apply(Edit::Right { select: false });
        assert_eq!(edit.caret(), 9);
        edit.apply(Edit::Right { select: false });
        assert_eq!(state(&edit), ("a🇫🇷", 9, 9..9));
    }

    #[test]
    fn shift_with_an_arrow_selects_and_unselects() {
        let mut edit = at("abc", 1, 1);
        edit.apply(Edit::Right { select: true });
        edit.apply(Edit::Right { select: true });
        assert_eq!((edit.caret(), edit.selection()), (3, 1..3));
        edit.apply(Edit::Left { select: true });
        assert_eq!((edit.caret(), edit.selection()), (2, 1..2));
        edit.apply(Edit::Left { select: true });
        edit.apply(Edit::Left { select: true });
        assert_eq!((edit.caret(), edit.selection()), (0, 0..1));
    }

    #[test]
    fn an_arrow_without_shift_ends_the_selection_at_its_side() {
        let mut edit = at("abcd", 1, 3);
        assert!(!edit.apply(Edit::Left { select: false }));
        assert_eq!((edit.caret(), edit.selection()), (1, 1..1));
        let mut edit = at("abcd", 3, 1);
        edit.apply(Edit::Right { select: false });
        assert_eq!((edit.caret(), edit.selection()), (3, 3..3));
    }

    #[test]
    fn home_and_end_go_to_the_ends_and_select_with_shift() {
        let mut edit = at("abc", 1, 1);
        assert!(!edit.apply(Edit::Home { select: false }));
        assert_eq!((edit.caret(), edit.selection()), (0, 0..0));
        edit.apply(Edit::End { select: false });
        assert_eq!((edit.caret(), edit.selection()), (3, 3..3));
        let mut edit = at("abc", 1, 1);
        edit.apply(Edit::Home { select: true });
        assert_eq!(edit.selection(), 0..1);
        edit.apply(Edit::End { select: true });
        assert_eq!((edit.caret(), edit.selection()), (3, 1..3));
    }

    #[test]
    fn select_all_then_typing_replaces_everything() {
        let mut edit = at("abc", 1, 1);
        assert!(!edit.apply(Edit::SelectAll));
        assert_eq!((edit.caret(), edit.selection()), (3, 0..3));
        edit.apply(Edit::Insert("z".into()));
        assert_eq!(state(&edit), ("z", 1, 1..1));
    }

    #[test]
    fn a_click_puts_the_caret_on_a_cluster_edge() {
        let mut edit = TextEdit::new("ae\u{301}b".into());
        assert!(!edit.apply(Edit::Place {
            index: 1,
            select: false
        }));
        assert_eq!((edit.caret(), edit.selection()), (1, 1..1));
        // Inside the accented e: before it.
        edit.apply(Edit::Place {
            index: 3,
            select: false,
        });
        assert_eq!(edit.caret(), 1);
        // Past the end: the end.
        edit.apply(Edit::Place {
            index: 99,
            select: false,
        });
        assert_eq!(edit.caret(), 5);
    }

    #[test]
    fn a_shift_click_extends_the_selection() {
        let mut edit = at("abcd", 1, 1);
        edit.apply(Edit::Place {
            index: 3,
            select: true,
        });
        assert_eq!((edit.caret(), edit.selection()), (3, 1..3));
    }
}

mod plugin_and_ime {
    use super::*;

    #[test]
    fn the_plugins_same_text_keeps_the_caret_and_another_moves_it_to_the_end() {
        let mut edit = at("abcd", 1, 2);
        edit.redrawn("abcd");
        assert_eq!(state(&edit), ("abcd", 2, 1..2));
        edit.redrawn("ABCDE");
        assert_eq!(state(&edit), ("ABCDE", 5, 5..5));
    }

    #[test]
    fn a_composition_shows_in_place_of_the_selection() {
        let mut edit = at("abcd", 1, 3);
        edit.compose("にほ".into());
        assert!(edit.composing());
        assert_eq!(edit.shown(), ("aにほd".into(), 7, 7..7));
        assert_eq!(edit.text(), "abcd", "the text waits for its result");
    }

    #[test]
    fn without_a_composition_the_text_shows_as_it_is() {
        let edit = at("abcd", 1, 3);
        assert_eq!(edit.shown(), ("abcd".into(), 3, 1..3));
    }

    #[test]
    fn the_result_replaces_the_selection_and_ends_the_composition() {
        let mut edit = at("abcd", 1, 3);
        edit.compose("にほ".into());
        assert!(edit.apply(Edit::Insert("日本".into())));
        assert!(!edit.composing());
        assert_eq!(state(&edit), ("a日本d", 7, 7..7));
    }

    #[test]
    fn a_cancelled_composition_leaves_the_text() {
        let mut edit = at("ab", 2, 2);
        edit.compose("x".into());
        edit.compose(String::new());
        assert!(!edit.composing());
        assert_eq!(edit.shown(), ("ab".into(), 2, 2..2));
    }

    #[test]
    fn any_edit_ends_the_composition() {
        let mut edit = at("ab", 2, 2);
        edit.compose("x".into());
        edit.apply(Edit::Left { select: false });
        assert!(!edit.composing());
    }
}

mod clicks {
    use super::*;

    /// Each character 10 points wide.
    fn width(text: &str) -> f64 {
        text.chars().count() as f64 * 10.0
    }

    #[test]
    fn a_click_finds_the_nearest_edge() {
        let edit = TextEdit::new("abc".into());
        assert_eq!(edit.index_at(0.0, &width), 0);
        assert_eq!(edit.index_at(14.0, &width), 1);
        assert_eq!(edit.index_at(16.0, &width), 2);
        // Halfway: the earlier edge.
        assert_eq!(edit.index_at(15.0, &width), 1);
    }

    #[test]
    fn a_click_outside_the_text_goes_to_its_nearer_end() {
        let edit = TextEdit::new("abc".into());
        assert_eq!(edit.index_at(-5.0, &width), 0);
        assert_eq!(edit.index_at(500.0, &width), 3);
        assert_eq!(TextEdit::default().index_at(7.0, &width), 0);
    }

    #[test]
    fn a_click_never_lands_inside_a_cluster() {
        // e and its accent count 20 points; the click near their middle goes to an edge.
        let edit = TextEdit::new("e\u{301}x".into());
        assert_eq!(edit.index_at(9.0, &width), 0);
        assert_eq!(edit.index_at(11.0, &width), 3);
    }

    #[test]
    fn a_click_on_a_zero_width_cluster_goes_to_its_earlier_edge() {
        let edit = TextEdit::new("a|b".into());
        let width = |s: &str| s.chars().filter(|&c| c != '|').count() as f64 * 10.0;
        assert_eq!(edit.index_at(10.0, &width), 1);
        assert_eq!(edit.cluster_at(10.0, &width), 2, "the cluster after it");
    }

    #[test]
    fn a_long_text_measures_only_a_few_prefixes() {
        // Prefix widths only grow, so a pointer move halves the edges each time it measures.
        let edit = TextEdit::new("a".repeat(4096));
        let calls = std::cell::Cell::new(0);
        let counted = |text: &str| {
            calls.set(calls.get() + 1);
            width(text)
        };
        assert_eq!(edit.index_at(20_004.0, &counted), 2000);
        assert_eq!(edit.index_at(20_006.0, &counted), 2001);
        assert_eq!(edit.cluster_at(20_006.0, &counted), 2000);
        assert!(calls.get() <= 3 * 16, "{} measures", calls.get());
    }
}

mod words {
    use super::*;

    #[test]
    fn a_word_and_a_run_of_punctuation_each_start_one_and_spaces_none() {
        assert_eq!(word_starts(""), [0usize; 0]);
        assert_eq!(word_starts("   "), [0usize; 0]);
        assert_eq!(word_starts("hello, world"), [0, 5, 7]);
        assert_eq!(word_starts("  lead  "), [2]);
        assert_eq!(word_starts("a?!b"), [0, 1, 3]);
    }

    #[test]
    fn one_mark_between_letters_or_digits_and_an_underscore_stay_in_the_word() {
        assert_eq!(word_starts("don't stop"), [0, 6]);
        assert_eq!(word_starts("don\u{2019}t"), [0]);
        assert_eq!(word_starts("3.14 rad"), [0, 5]);
        assert_eq!(word_starts("snake_case x"), [0, 11]);
        assert_eq!(word_starts("a..b"), [0, 1, 3], "two marks split it");
        assert_eq!(word_starts("end. x"), [0, 3, 5], "a mark at its end");
    }

    #[test]
    fn a_letter_keeps_its_accents() {
        assert_eq!(word_starts("cafe\u{301} au"), [0, 7]);
    }

    #[test]
    fn each_emoji_and_each_ideograph_is_a_word_and_kana_runs_are_one() {
        assert_eq!(word_starts("hi 😀👍🏽 yo"), [0, 3, 7, 16]);
        assert_eq!(
            word_starts("👨\u{200D}👩\u{200D}👧"),
            [0],
            "a ZWJ family is one"
        );
        assert_eq!(word_starts("日本語テキスト"), [0, 3, 6, 9]);
        assert_eq!(word_starts("ab日本"), [0, 2, 5]);
        assert_eq!(word_starts("🇨🇦 ok"), [0, 9], "a flag");
    }

    #[test]
    fn ctrl_arrows_go_to_the_word_starts_on_either_side() {
        let mut edit = TextEdit::new("hello, world".into());
        let mut stops = Vec::new();
        for _ in 0..4 {
            assert!(!edit.apply(Edit::WordLeft { select: false }));
            stops.push(edit.caret());
        }
        assert_eq!(stops, [7, 5, 0, 0]);
        stops.clear();
        for _ in 0..4 {
            edit.apply(Edit::WordRight { select: false });
            stops.push(edit.caret());
        }
        assert_eq!(stops, [5, 7, 12, 12], "the last word goes to the end");
    }

    #[test]
    fn ctrl_shift_arrows_select_and_without_shift_end_the_selection() {
        let mut edit = TextEdit::new("hello world".into());
        edit.apply(Edit::WordLeft { select: true });
        assert_eq!((edit.caret(), edit.selection()), (6, 6..11));
        edit.apply(Edit::WordLeft { select: true });
        assert_eq!(edit.selection(), 0..11);
        edit.apply(Edit::WordRight { select: false });
        assert_eq!((edit.caret(), edit.selection()), (6, 6..6));
    }

    #[test]
    fn ctrl_backspace_and_ctrl_delete_delete_to_the_word_starts() {
        let mut edit = TextEdit::new("hello, world".into());
        assert!(edit.apply(Edit::WordBackspace));
        assert_eq!(state(&edit), ("hello, ", 7, 7..7));
        edit.apply(Edit::Home { select: false });
        assert!(!edit.apply(Edit::WordBackspace), "nothing before the start");
        assert!(edit.apply(Edit::WordDelete));
        assert_eq!(state(&edit), (", ", 0, 0..0));
        assert!(edit.apply(Edit::WordDelete), "to the end after the last");
        assert_eq!(state(&edit), ("", 0, 0..0));
        assert!(!edit.apply(Edit::WordDelete));
    }

    #[test]
    fn ctrl_backspace_and_ctrl_delete_delete_only_the_selection() {
        let mut edit = at("one two three", 4, 6);
        assert!(edit.apply(Edit::WordBackspace));
        assert_eq!(state(&edit), ("one o three", 4, 4..4));
        let mut edit = at("one two three", 4, 6);
        assert!(edit.apply(Edit::WordDelete));
        assert_eq!(state(&edit), ("one o three", 4, 4..4));
    }
}

mod clipboard {
    use super::*;

    #[test]
    fn the_selected_text_is_what_copy_takes() {
        assert_eq!(at("abcd", 1, 3).selected(), "bc");
        assert_eq!(at("abcd", 3, 1).selected(), "bc");
        assert_eq!(TextEdit::new("abcd".into()).selected(), "");
    }

    #[test]
    fn cut_deletes_the_selection_and_nothing_without_one() {
        let mut edit = at("abcd", 1, 3);
        assert!(edit.apply(Edit::Cut));
        assert_eq!(state(&edit), ("ad", 1, 1..1));
        assert!(!edit.apply(Edit::Cut), "nothing selected");
        assert_eq!(state(&edit), ("ad", 1, 1..1));
    }

    #[test]
    fn paste_puts_one_line_in_place_of_the_selection() {
        let mut edit = at("abcd", 1, 3);
        assert!(edit.apply(Edit::Paste("x\r\ny\nz\u{2028}w\u{2029}\tv\u{85}".into())));
        assert_eq!(state(&edit), ("axyzwvd", 6, 6..6));
        assert!(
            !edit.apply(Edit::Paste("\r\n".into())),
            "only line breaks, nothing selected"
        );
        assert!(edit.apply(Edit::Paste("😀".into())));
        assert_eq!(edit.text(), "axyzwv😀d");
    }
}

mod scrolling {
    use super::*;

    #[test]
    fn text_that_fits_doesnt_scroll() {
        let mut edit = TextEdit::new("abc".into());
        assert_eq!(edit.scroll(24.0, 24.0, 100.0), 0.0);
        assert_eq!(edit.scroll(0.0, 24.0, 100.0), 0.0);
    }

    #[test]
    fn the_text_moves_only_as_far_as_the_caret_needs() {
        let mut edit = TextEdit::new("a".repeat(25));
        assert_eq!(
            edit.scroll(150.0, 200.0, 100.0),
            50.0,
            "past the right edge"
        );
        assert_eq!(edit.scroll(120.0, 200.0, 100.0), 50.0, "in view: still");
        assert_eq!(edit.scroll(60.0, 200.0, 100.0), 50.0, "at the left edge");
        assert_eq!(edit.scroll(30.0, 200.0, 100.0), 30.0, "past the left edge");
        assert_eq!(edit.scroll(200.0, 200.0, 100.0), 100.0, "at the end");
    }

    #[test]
    fn shorter_text_moves_back_so_no_space_is_left_after_it() {
        let mut edit = TextEdit::new("a".repeat(25));
        edit.scroll(200.0, 200.0, 100.0);
        assert_eq!(edit.scroll(150.0, 150.0, 100.0), 50.0);
        assert_eq!(edit.scroll(80.0, 80.0, 100.0), 0.0, "it fits again");
    }

    #[test]
    fn a_field_with_no_room_follows_the_caret() {
        let mut edit = TextEdit::new("abc".into());
        assert_eq!(edit.scroll(16.0, 24.0, -2.0), 16.0);
    }

    #[test]
    fn new_text_from_the_plugin_starts_unscrolled() {
        let mut edit = TextEdit::new("a".repeat(25));
        edit.scroll(200.0, 200.0, 100.0);
        edit.redrawn("b");
        assert_eq!(edit.scroll(8.0, 8.0, 100.0), 0.0);
    }
}

mod double_clicks {
    use super::*;

    fn word(text: &str, index: usize) -> TextEdit {
        let mut edit = TextEdit::new(text.to_owned());
        assert!(!edit.apply(Edit::SelectWord { index }), "the text holds");
        edit
    }

    #[test]
    fn a_double_click_selects_the_word_and_the_spaces_after_it() {
        assert_eq!(state(&word("hello world", 2)), ("hello world", 6, 0..6));
        assert_eq!(state(&word("hello world", 0)), ("hello world", 6, 0..6));
        assert_eq!(state(&word("hello world", 6)), ("hello world", 11, 6..11));
    }

    #[test]
    fn past_the_end_it_selects_the_last_word() {
        assert_eq!(state(&word("hello world", 11)), ("hello world", 11, 6..11));
        assert_eq!(state(&word("hello world", 99)), ("hello world", 11, 6..11));
    }

    #[test]
    fn punctuation_leading_spaces_and_an_empty_text_are_words_of_their_own() {
        assert_eq!(state(&word("foo, bar", 3)), ("foo, bar", 5, 3..5));
        assert_eq!(state(&word("  hi", 1)), ("  hi", 2, 0..2));
        assert_eq!(state(&word("", 0)), ("", 0, 0..0));
    }

    #[test]
    fn a_drag_after_it_extends_the_selection_a_word_at_a_time() {
        let mut edit = word("one two three", 5);
        edit.apply(Edit::Place {
            index: 9,
            select: true,
        });
        assert_eq!(edit.selection(), 4..13, "forward: to the word's end");
        assert_eq!(edit.caret(), 13);
        edit.apply(Edit::Place {
            index: 1,
            select: true,
        });
        assert_eq!(edit.selection(), 0..8, "backward: from the word's end");
        assert_eq!(edit.caret(), 0);
        edit.apply(Edit::Place {
            index: 6,
            select: true,
        });
        assert_eq!(edit.selection(), 4..8, "back on the word: the word");
        assert_eq!(edit.caret(), 8, "its end");
    }

    #[test]
    fn a_click_or_a_key_ends_the_word_at_a_time_drag() {
        let mut edit = word("one two three", 5);
        edit.apply(Edit::Place {
            index: 5,
            select: false,
        });
        edit.apply(Edit::Place {
            index: 9,
            select: true,
        });
        assert_eq!(edit.selection(), 5..9, "a click");
        let mut edit = word("one two three", 5);
        edit.apply(Edit::Right { select: true });
        edit.apply(Edit::Place {
            index: 10,
            select: true,
        });
        assert_eq!(edit.selection(), 4..10, "a key");
    }

    #[test]
    fn the_cluster_under_the_pointer_is_the_one_it_is_in() {
        let edit = TextEdit::new("abc".into());
        let width = |s: &str| 8.0 * s.chars().count() as f64;
        assert_eq!(edit.cluster_at(-5.0, &width), 0);
        assert_eq!(edit.cluster_at(0.0, &width), 0);
        assert_eq!(edit.cluster_at(7.9, &width), 0, "its right half");
        assert_eq!(edit.cluster_at(8.0, &width), 1);
        assert_eq!(edit.cluster_at(500.0, &width), 3);
        assert_eq!(TextEdit::default().cluster_at(7.0, &width), 0);
    }
}
