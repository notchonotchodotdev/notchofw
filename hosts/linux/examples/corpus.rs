//! The render corpus as the Linux renderer draws it (spec §17, renderer parity), against the PNGs in
//! `hosts/linux/snapshots`, as `RenderSnapshotTests` checks the Mac's: each tree in a fixed box per
//! slot (320 × 120 pt expanded, 84 × 32 pt compact) on the notch's black, at 1×, in GTK's dark
//! style, with English words, UTC and a fixed time. It needs a display (CI runs it on Xvfb, in
//! `hosts/smoke.integration.test.ts`): `corpus <references> <artifacts>`.
//!
//! An image that differs or has no reference fails, and what was drawn goes to `<artifacts>` for
//! review. While the references folder holds no PNG at all (before the first set is recorded, since
//! only Linux can draw them), it writes every image there and passes, saying so: copy the reviewed
//! images into the folder to record the set.

#[cfg(all(target_os = "linux", not(loom)))]
fn main() {
    linux::main();
}

#[cfg(not(all(target_os = "linux", not(loom))))]
fn main() {}

#[cfg(all(target_os = "linux", not(loom)))]
mod linux {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, Instant};
    use std::{env, fs, process};

    use gtk::prelude::*;
    use gtk::{gdk, glib, graphene};
    use notcho_hostkit::arrange::SlotBoxes;
    use notcho_hostkit::geometry::Rect;
    use notcho_hostkit::host_text::HostText;
    use notcho_hostkit::images::ImageStore;
    use notcho_hostkit::layout::{Cross, Placement};
    use notcho_hostkit::render::{RenderNode, right_to_left};
    use notcho_hostkit::trees::Shown;
    use notcho_linux::format::Formatter;
    use notcho_linux::render::{self, Context, IslandView, SlotTree};
    use notcho_protocol::tree::{Mode, Slot, validate};
    use serde_json::Value;

    const CORPUS: &str =
        include_str!("../../../crates/notcho-protocol/tests/fixtures/render-corpus.json");
    /// The time every `DateText` draws, as the Mac's snapshots.
    const NOW: f64 = 45_296.0;
    /// Of each image's pixels, the share that must match, and how far a channel may stray (of 255)
    /// for a pixel to match: anti-aliased text differs a little between machines.
    const PRECISION: f64 = 0.995;
    const TOLERANCE: u8 = 24;

    pub fn main() {
        let args: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
        let [references, artifacts] = &args[..] else {
            eprintln!("usage: corpus <references> <artifacts>");
            process::exit(2);
        };
        gtk::init().unwrap_or_else(|e| fail(&format!("GTK didn't start: {e}")));
        let display = gdk::Display::default().unwrap_or_else(|| fail("no display"));
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(true);
        }
        let css = gtk::CssProvider::new();
        css.load_from_string(&format!(
            "window.corpus {{ background: black; }}\n{}",
            render::CSS
        ));
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let recorded = fs::read_dir(references)
            .map(|entries| {
                entries
                    .flatten()
                    .any(|e| e.path().extension().is_some_and(|x| x == "png"))
            })
            .unwrap_or(false);
        fs::create_dir_all(artifacts).unwrap_or_else(|e| fail(&e.to_string()));
        let cases: Vec<Value> = serde_json::from_str(CORPUS).expect("the corpus parses");
        let mut failed = Vec::new();
        for case in &cases {
            let name = case["name"].as_str().expect("a name");
            let slot = case["slot"].as_str().expect("a slot");
            let drawn = draw(slot, &case["tree"], case["locale"].as_str());
            let reference = references.join(format!("{name}.png"));
            let matches = recorded
                && gdk::Texture::from_filename(&reference)
                    .is_ok_and(|reference| alike(&reference, &drawn));
            if !matches {
                let out = artifacts.join(format!("{name}.png"));
                drawn
                    .save_to_png(&out)
                    .unwrap_or_else(|e| fail(&e.to_string()));
                failed.push(name.to_owned());
            }
        }
        if !recorded {
            // not localized: the test's output
            eprintln!(
                "no Linux corpus references in {} yet: the {} images drawn are in {}; review them \
                 and copy them there to record the set",
                references.display(),
                failed.len(),
                artifacts.display()
            );
            return;
        }
        if !failed.is_empty() {
            eprintln!(
                "{} corpus images differ from {} or have no reference: {}; drawn in {}",
                failed.len(),
                references.display(),
                failed.join(", "),
                artifacts.display()
            );
            process::exit(1);
        }
    }

    fn fail(message: &str) -> ! {
        eprintln!("corpus: {message}");
        process::exit(2);
    }

    /// `tree` in `slot`'s box as the app draws it, as a texture.
    fn draw(slot: &str, tree: &Value, locale: Option<&str>) -> gdk::Texture {
        let slot = *Slot::ALL.iter().find(|s| s.name() == slot).expect("a slot");
        let node = validate(slot, &tree.to_string(), Mode::Production)
            .expect("a corpus tree is valid")
            .root
            .expect("a corpus tree has a root");
        let node = RenderNode::new(&node);
        let (width, height) = if slot == Slot::Expanded {
            (320.0, 120.0)
        } else {
            (84.0, 32.0)
        };
        let rtl = right_to_left(locale);
        let window = gtk::Window::new();
        window.add_css_class("corpus");
        window.set_decorated(false);
        window.set_default_size(width as i32, height as i32);
        let mut view = IslandView::new(Rc::new(|_| {}));
        window.set_child(Some(&view.fixed));
        window.present();
        let images = ImageStore::default();
        let text = HostText::new(&[]);
        let formatter = Formatter {
            text: HostText::new(&[]),
            decimal: ".".into(),
            group: ",".into(),
            twelve_hour: true,
            strftime: Box::new(|at, pattern| {
                glib::DateTime::from_unix_utc(at.floor() as i64)
                    .and_then(|time| time.format(pattern))
                    .map(|text| text.to_string())
                    .unwrap_or_default()
            }),
        };
        let context = Context {
            images: &images,
            formatter: &formatter,
            now: NOW,
            elapsed: 0.0,
            reduce_motion: false,
            right_to_left: rtl,
            text: &text,
        };
        let area = Rect::new(0.0, 0.0, width, height);
        let placement = if slot == Slot::Expanded {
            SlotBoxes::expanded_placement(rtl)
        } else {
            Placement::new(Cross::Start, Cross::Start)
        };
        let slots = [SlotTree {
            slot,
            shown: Shown {
                plugin: "p",
                revision: 1,
                run: 0,
                tree: &node,
            },
            area,
            placement,
            clip: area,
        }];
        view.show(&[], None, &slots, None, (width, height), &context);
        settle(&window);
        // Again, now that the controls are realized.
        view.show(&[], None, &slots, None, (width, height), &context);
        settle(&window);
        let paintable = gtk::WidgetPaintable::new(Some(&view.fixed));
        let snapshot = gtk::Snapshot::new();
        snapshot.append_color(
            &gdk::RGBA::BLACK,
            &graphene::Rect::new(0.0, 0.0, width as f32, height as f32),
        );
        paintable.snapshot(&snapshot, width, height);
        let node = snapshot.to_node().expect("something was drawn");
        let renderer = window
            .native()
            .and_then(|n| n.renderer())
            .expect("a realized window has a renderer");
        let texture = renderer.render_texture(
            &node,
            Some(&graphene::Rect::new(0.0, 0.0, width as f32, height as f32)),
        );
        window.destroy();
        texture
    }

    /// Runs the main loop until the window has drawn, at most a second.
    fn settle(window: &gtk::Window) {
        let context = glib::MainContext::default();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) && (!window.is_mapped() || context.pending())
        {
            context.iteration(false);
        }
        // A frame for the layout to settle.
        let until = Instant::now() + Duration::from_millis(50);
        while Instant::now() < until {
            context.iteration(false);
        }
    }

    /// Whether `drawn` matches `reference`: the same size, and enough pixels within the tolerance.
    fn alike(reference: &gdk::Texture, drawn: &gdk::Texture) -> bool {
        if (reference.width(), reference.height()) != (drawn.width(), drawn.height()) {
            return false;
        }
        let pixels = |texture: &gdk::Texture| {
            let stride = texture.width() as usize * 4;
            let mut bytes = vec![0; stride * texture.height() as usize];
            texture.download(&mut bytes, stride);
            bytes
        };
        let (a, b) = (pixels(reference), pixels(drawn));
        let total = a.len() / 4;
        let matching = a
            .chunks(4)
            .zip(b.chunks(4))
            .filter(|(p, q)| p.iter().zip(*q).all(|(x, y)| x.abs_diff(*y) <= TOLERANCE))
            .count();
        matching as f64 >= total as f64 * PRECISION
    }
}
