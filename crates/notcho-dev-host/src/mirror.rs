//! The core's frames on their way to the tab, with the latest of each stream kept: the simulator
//! empties its picture whenever a tab (re)connects (spec §16), so the current picture is sent
//! again on [`Mirror::replay`]. A tab drops frames not newer than its last of the same stream, so
//! a replay changes nothing for a tab that has them.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use notcho_core::host::{Image, Presenter};
use notcho_protocol::frame::{RenderFrame, StateFrame};
use notcho_protocol::geometry::DisplayId;

/// A `Presenter` that passes frames on and remembers the current picture.
pub struct Mirror {
    tab: Arc<dyn Presenter>,
    picture: Mutex<Picture>,
}

#[derive(Default)]
struct Picture {
    states: HashMap<DisplayId, StateFrame>,
    /// Each plugin's render frames folded into one, as the tab folds them (§10.1).
    trees: BTreeMap<String, RenderFrame>,
}

impl Mirror {
    pub fn new(tab: Arc<dyn Presenter>) -> Self {
        Self {
            tab,
            picture: Mutex::default(),
        }
    }

    /// Sends the current picture again: each display's latest state frame and each plugin's trees.
    pub fn replay(&self) {
        // Held while sending, so a replay never overtakes a newer frame on its way.
        let picture = self.picture();
        for frame in picture.states.values() {
            self.tab.apply_state(frame.clone());
        }
        for frame in picture.trees.values() {
            self.tab.render(frame.clone());
        }
    }

    /// Forgets the trees of plugins that aren't `loaded` any more, so a replay doesn't bring back
    /// the picture of a plugin that has since unloaded.
    pub fn keep_plugins(&self, loaded: impl Fn(&str) -> bool) {
        self.picture().trees.retain(|plugin, _| loaded(plugin));
    }

    fn picture(&self) -> MutexGuard<'_, Picture> {
        self.picture.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Presenter for Mirror {
    fn apply_state(&self, frame: StateFrame) {
        let mut picture = self.picture();
        picture.states.insert(frame.display.clone(), frame.clone());
        self.tab.apply_state(frame);
    }

    fn render(&self, frame: RenderFrame) {
        let mut picture = self.picture();
        let folded = picture
            .trees
            .entry(frame.plugin.clone())
            .or_insert_with(|| frame.clone());
        folded.seq = frame.seq;
        folded.revision = frame.revision;
        folded.slots.extend(frame.slots.clone());
        self.tab.render(frame);
    }

    /// Passed on; the tab's link keeps the images itself for a tab that connects later.
    fn image(&self, plugin: String, src: String, image: Image) {
        self.tab.image(plugin, src, image);
    }

    fn forget_images(&self, plugin: String) {
        self.tab.forget_images(plugin);
    }
}
