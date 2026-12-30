//! Plugins' decoded images by plugin and `src`, as the core's `Presenter::image` hands them over
//! (spec §10.5), for `Image` nodes to draw: `NotchoHostKit`'s `ImageStore`. It keeps the core's
//! budget of decoded bytes (§20) and evicts as the core's cache does, the least recently put or
//! shown first, because the core sends each image once. `I` is what the host draws: a Direct2D
//! bitmap on Windows, a cairo surface on Linux.

use std::collections::HashMap;

/// The core's image cache at the largest scale: Windows and Linux displays reach 3×, and a store
/// smaller than the core's cache would drop images the core still counts as sent.
pub const BUDGET: usize = notcho_core::network::MAX_IMAGE_CACHE_BYTES;

type Key = (String, String);

pub struct ImageStore<I> {
    images: HashMap<Key, (I, usize)>,
    /// Least recently used first.
    recent: Vec<Key>,
    used: usize,
    budget: usize,
}

impl<I> Default for ImageStore<I> {
    fn default() -> Self {
        Self::new(BUDGET)
    }
}

impl<I> ImageStore<I> {
    pub fn new(budget: usize) -> Self {
        Self {
            images: HashMap::new(),
            recent: Vec::new(),
            used: 0,
            budget,
        }
    }

    pub fn budget(&self) -> usize {
        self.budget
    }

    /// The bytes kept.
    pub fn used(&self) -> usize {
        self.used
    }

    pub fn image(&self, plugin: &str, src: &str) -> Option<&I> {
        self.images
            .get(&(plugin.to_owned(), src.to_owned()))
            .map(|(image, _)| image)
    }

    /// Keeps `image`, `bytes` big, as `plugin`'s from `src`, replacing an older one and evicting
    /// the least recently used until it fits. One larger than the whole budget isn't kept.
    pub fn put(&mut self, plugin: &str, src: &str, image: I, bytes: usize) {
        let key = (plugin.to_owned(), src.to_owned());
        self.remove(|k| *k == key);
        if bytes > self.budget {
            return;
        }
        while self.used + bytes > self.budget {
            let oldest = self.recent[0].clone();
            self.remove(|k| *k == oldest);
        }
        self.images.insert(key.clone(), (image, bytes));
        self.recent.push(key);
        self.used += bytes;
    }

    /// `plugin` drew a frame showing `srcs`: they are now the most recently used.
    pub fn shown(&mut self, plugin: &str, srcs: &[&str]) {
        for src in srcs {
            let key = (plugin.to_owned(), (*src).to_owned());
            if let Some(index) = self.recent.iter().position(|k| *k == key) {
                let key = self.recent.remove(index);
                self.recent.push(key);
            }
        }
    }

    /// Drops every image of `plugin`, which the core forgot.
    pub fn forget(&mut self, plugin: &str) {
        self.remove(|(p, _)| p == plugin);
    }

    fn remove(&mut self, matches: impl Fn(&Key) -> bool) {
        let (gone, kept) = self.recent.drain(..).partition(|k| matches(k));
        self.recent = kept;
        for key in gone {
            self.used -= self.images.remove(&key).map_or(0, |(_, bytes)| bytes);
        }
    }
}

/// The core's `width` × `height` pixels of 8-bit RGBA, row by row and not premultiplied, as
/// premultiplied BGRA, which Direct2D's `B8G8R8A8` and cairo's `ARGB32` (on a little-endian
/// machine) take; `None` unless the bytes are exactly that many.
pub fn premultiplied_bgra(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    let pixels = (width as usize).checked_mul(height as usize)?;
    if pixels == 0 || pixels.checked_mul(4)? != rgba.len() {
        return None;
    }
    Some(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let alpha = u16::from(p[3]);
                // Rounded to the nearest, as 255 × 255 / 255 stays 255.
                let times = |c: u8| ((u16::from(c) * alpha + 127) / 255) as u8;
                [times(p[2]), times(p[1]), times(p[0]), p[3]]
            })
            .collect(),
    )
}
