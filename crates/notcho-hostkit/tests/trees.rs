//! The trees the core renders, kept per plugin and slot, and which a notch shows (spec §9.5,
//! §10.1): `NotchoHostKit`'s `PanelContent`.

use notcho_hostkit::render::RenderNode;
use notcho_hostkit::trees::Trees;
use notcho_protocol::component::Component;
use notcho_protocol::frame::VisiblePlugins;
use notcho_protocol::tree::Slot;

fn frame(seq: u64, plugin: &str, revision: u64, slots: &str) -> String {
    format!(r#"{{"seq":{seq},"plugin":"{plugin}","revision":{revision},"slots":{{{slots}}}}}"#)
}

fn text(value: &str) -> String {
    format!(r#"{{"type":"Text","props":{{"value":"{value}"}}}}"#)
}

fn value(node: Option<&RenderNode>) -> Option<String> {
    match &node?.component {
        Component::Text(t) => t.value.clone(),
        _ => None,
    }
}

#[test]
fn a_frame_keeps_its_plugins_trees_by_slot() {
    let mut trees = Trees::default();
    let slots = format!(
        r#""expanded":{},"compactLeading":{}"#,
        text("big"),
        text("small")
    );
    assert_eq!(trees.apply(&frame(1, "p", 4, &slots)), Ok(Some("p".into())));
    assert_eq!(value(trees.tree("p", Slot::Expanded)), Some("big".into()));
    assert_eq!(
        value(trees.tree("p", Slot::CompactLeading)),
        Some("small".into())
    );
    assert!(trees.tree("p", Slot::CompactTrailing).is_none());
    assert!(trees.tree("q", Slot::Expanded).is_none());
    assert_eq!(trees.revision("p"), Some(4));
    assert_eq!(trees.revision("q"), None);
}

#[test]
fn a_slot_left_out_is_unchanged_and_null_empties_it() {
    let mut trees = Trees::default();
    let both = format!(r#""expanded":{},"compactLeading":{}"#, text("a"), text("b"));
    trees.apply(&frame(1, "p", 1, &both)).unwrap();
    trees
        .apply(&frame(2, "p", 2, r#""expanded":null"#))
        .unwrap();
    assert!(trees.tree("p", Slot::Expanded).is_none());
    assert_eq!(
        value(trees.tree("p", Slot::CompactLeading)),
        Some("b".into())
    );
    assert_eq!(trees.revision("p"), Some(2));
}

#[test]
fn a_frame_older_than_its_plugins_last_is_dropped() {
    let mut trees = Trees::default();
    trees
        .apply(&frame(5, "p", 5, &format!(r#""expanded":{}"#, text("new"))))
        .unwrap();
    assert_eq!(
        trees.apply(&frame(4, "p", 4, &format!(r#""expanded":{}"#, text("old")))),
        Ok(None)
    );
    assert_eq!(value(trees.tree("p", Slot::Expanded)), Some("new".into()));
    assert_eq!(trees.revision("p"), Some(5));
    assert_eq!(
        trees.apply(&frame(1, "q", 1, &format!(r#""expanded":{}"#, text("q")))),
        Ok(Some("q".into())),
        "each plugin is its own stream"
    );
}

#[test]
fn a_frame_that_doesnt_parse_changes_nothing() {
    let mut trees = Trees::default();
    assert!(trees.apply("{").is_err());
    assert!(
        trees.apply(r#"{"seq":1,"revision":1,"slots":{}}"#).is_err(),
        "no plugin"
    );
    assert!(
        trees
            .apply(r#"{"plugin":"p","revision":1,"slots":{}}"#)
            .is_err(),
        "no seq"
    );
    assert!(trees.apply(r#"[]"#).is_err());
    assert!(
        trees
            .apply(&frame(
                1,
                "p",
                1,
                r#""expanded":{"type":"Text","props":{"value":5}}"#
            ))
            .is_err(),
        "an invalid tree"
    );
    assert!(trees.tree("p", Slot::Expanded).is_none());
    assert_eq!(
        trees.apply(&frame(1, "p", 1, &format!(r#""expanded":{}"#, text("ok")))),
        Ok(Some("p".into())),
        "a refused frame isn't taken as the stream's last"
    );
}

#[test]
fn a_notch_shows_the_compact_owners_compact_slots_and_the_pages_expanded_slot() {
    let mut trees = Trees::default();
    let all = |name: &str| {
        format!(
            r#""compactLeading":{},"compactTrailing":{},"expanded":{}"#,
            text(&format!("{name} leading")),
            text(&format!("{name} trailing")),
            text(&format!("{name} expanded"))
        )
    };
    trees.apply(&frame(1, "c", 3, &all("c"))).unwrap();
    trees.apply(&frame(1, "p", 7, &all("p"))).unwrap();
    let content = trees.content(&VisiblePlugins {
        compact: Some("c".into()),
        page: Some("p".into()),
        pages: vec!["p".into()],
    });
    assert_eq!(
        value(content.compact_leading.map(|s| s.tree)),
        Some("c leading".into())
    );
    assert_eq!(
        value(content.compact_trailing.map(|s| s.tree)),
        Some("c trailing".into())
    );
    let expanded = content.expanded.unwrap();
    assert_eq!(value(Some(expanded.tree)), Some("p expanded".into()));
    assert_eq!((expanded.plugin, expanded.revision), ("p", 7));
    assert_eq!(content.compact_leading.unwrap().revision, 3);

    let none = trees.content(&VisiblePlugins::default());
    assert!(none.compact_leading.is_none() && none.compact_trailing.is_none());
    assert!(none.expanded.is_none());
    let unknown = trees.content(&VisiblePlugins {
        compact: Some("gone".into()),
        page: Some("gone".into()),
        pages: vec![],
    });
    assert!(unknown.compact_leading.is_none() && unknown.expanded.is_none());
}

#[test]
fn a_revision_not_above_the_last_starts_a_new_run_without_the_old_trees() {
    let mut trees = Trees::default();
    let both = format!(r#""expanded":{},"compactLeading":{}"#, text("a"), text("b"));
    // A first revision of 0 is a run's start, not a new run.
    trees.apply(&frame(1, "q", 0, &both)).unwrap();
    let q = VisiblePlugins {
        compact: None,
        page: Some("q".into()),
        pages: Vec::new(),
    };
    assert_eq!(trees.content(&q).expanded.unwrap().run, 0);
    trees.apply(&frame(1, "p", 5, &both)).unwrap();
    let visible = VisiblePlugins {
        compact: Some("p".into()),
        page: Some("p".into()),
        pages: Vec::new(),
    };
    assert_eq!(trees.content(&visible).expanded.unwrap().run, 0);
    trees.apply(&frame(2, "p", 6, "")).unwrap();
    assert_eq!(
        trees.content(&visible).expanded.unwrap().run,
        0,
        "a later revision"
    );
    trees
        .apply(&frame(3, "p", 6, &format!(r#""expanded":{}"#, text("c"))))
        .unwrap();
    let content = trees.content(&visible);
    assert!(
        content.compact_leading.is_none(),
        "the old run's trees went"
    );
    let expanded = content.expanded.unwrap();
    assert_eq!((expanded.run, expanded.revision), (1, 6));
    assert_eq!(value(Some(expanded.tree)), Some("c".into()));
}
