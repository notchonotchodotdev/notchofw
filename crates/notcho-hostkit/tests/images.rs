//! Plugins' decoded images as the core hands them over (spec §10.5, §20): `NotchoHostKit`'s
//! `ImageStoreTests`, with the pixels converted for Direct2D and cairo.

use notcho_hostkit::images::{BUDGET, ImageStore, premultiplied_bgra};

/// A store of named images, each `bytes` big.
fn store(budget: usize) -> ImageStore<&'static str> {
    ImageStore::new(budget)
}

#[test]
fn the_budget_is_the_cores_image_cache_at_the_largest_scale() {
    // Windows and Linux displays reach 3×, where the core keeps three 1920 px squares.
    assert_eq!(BUDGET, notcho_core::network::MAX_IMAGE_CACHE_BYTES);
    assert_eq!(BUDGET, 3 * 1920 * 1920 * 4);
    assert_eq!(ImageStore::<()>::default().budget(), BUDGET);
}

#[test]
fn an_image_is_kept_per_plugin_and_source() {
    let mut s = store(100);
    s.put("p", "a.png", "pa", 10);
    s.put("q", "a.png", "qa", 10);
    assert_eq!(s.image("p", "a.png"), Some(&"pa"));
    assert_eq!(s.image("q", "a.png"), Some(&"qa"));
    assert_eq!(s.image("p", "b.png"), None);
    assert_eq!(s.used(), 20);
}

#[test]
fn a_newer_image_for_a_source_replaces_it() {
    let mut s = store(100);
    s.put("p", "a", "old", 30);
    s.put("p", "a", "new", 10);
    assert_eq!(s.image("p", "a"), Some(&"new"));
    assert_eq!(s.used(), 10);
}

#[test]
fn the_least_recently_put_or_shown_goes_first_to_fit() {
    let mut s = store(30);
    s.put("p", "a", "a", 10);
    s.put("p", "b", "b", 10);
    s.put("p", "c", "c", 10);
    s.shown("p", &["a", "missing"]);
    s.put("p", "d", "d", 15);
    assert_eq!(s.image("p", "b"), None, "least recently used");
    assert_eq!(s.image("p", "c"), None, "next, to make room");
    assert_eq!(s.image("p", "a"), Some(&"a"), "shown since");
    assert_eq!(s.image("p", "d"), Some(&"d"));
    assert_eq!(s.used(), 25);
}

#[test]
fn shown_only_touches_its_own_plugins_images() {
    let mut s = store(20);
    s.put("p", "a", "pa", 10);
    s.put("q", "b", "qb", 10);
    s.shown("q", &["a"]);
    s.put("r", "c", "rc", 10);
    assert_eq!(s.image("p", "a"), None);
    assert_eq!(s.image("q", "b"), Some(&"qb"));
}

#[test]
fn an_image_larger_than_the_budget_isnt_kept_and_evicts_nothing() {
    let mut s = store(20);
    s.put("p", "a", "a", 10);
    s.put("p", "huge", "huge", 21);
    assert_eq!(s.image("p", "huge"), None);
    assert_eq!(s.image("p", "a"), Some(&"a"));
    s.put("p", "exact", "exact", 20);
    assert_eq!(
        s.image("p", "exact"),
        Some(&"exact"),
        "the whole budget fits"
    );
}

#[test]
fn forgetting_a_plugin_drops_its_images_only() {
    let mut s = store(100);
    s.put("p", "a", "pa", 10);
    s.put("p", "b", "pb", 10);
    s.put("q", "a", "qa", 10);
    s.forget("p");
    assert_eq!(s.image("p", "a"), None);
    assert_eq!(s.image("p", "b"), None);
    assert_eq!(s.image("q", "a"), Some(&"qa"));
    assert_eq!(s.used(), 10);
}

#[test]
fn pixels_become_premultiplied_bgra() {
    let rgba = [255, 0, 0, 255, 100, 200, 50, 128, 9, 9, 9, 0];
    assert_eq!(
        premultiplied_bgra(3, 1, &rgba),
        Some(vec![0, 0, 255, 255, 25, 100, 50, 128, 0, 0, 0, 0])
    );
}

#[test]
fn pixels_of_the_wrong_size_are_refused() {
    assert_eq!(premultiplied_bgra(2, 1, &[0; 4]), None, "too few");
    assert_eq!(premultiplied_bgra(1, 1, &[0; 8]), None, "too many");
    assert_eq!(premultiplied_bgra(0, 1, &[]), None, "no width");
    assert_eq!(premultiplied_bgra(1, 0, &[]), None, "no height");
    assert_eq!(
        premultiplied_bgra(u32::MAX, u32::MAX, &[0; 4]),
        None,
        "a size that overflows"
    );
}
