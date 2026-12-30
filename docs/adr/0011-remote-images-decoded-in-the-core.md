# 0011. Remote images decoded in the core with the `image` crate

- **Status:** Accepted
- **Date:** 2026-12-23
- **Ticket:** NOT-88 (T-904)

## Context

`Image.src` may be an `https:` URL (spec §10.5). The file comes from any server a plugin may reach, so it is hostile input: it may lie about its type (an SVG served as `image/png`), claim a 10,000 × 10,000 canvas to exhaust memory, or be cut short. Only PNG, JPEG, GIF (first frame) and WebP are allowed, at most 4096 px a side. Native decoders (ImageIO on macOS) are a large attack surface the renderer should not expose to plugin-chosen files.

## Decision

We will fetch remote images through the core's `Fetcher`, as the plugin's own `fetch`, and decode them in the core with `image` 0.25, pinned, with default features off and only `png`, `jpeg`, `gif` and `webp` (pure Rust: `png`, `zune-jpeg`, `gif`, `image-webp`). The format is guessed from the bytes and must be one of the four; `Content-Type` is ignored. The reader's limits cap each side at 4096 px, which it checks against the header before allocating. Anything that fails to decode, a truncated file included, is malformed. The result is 8-bit RGBA, which is what the renderer gets. Decoded images are kept in an LRU cache per plugin and URL with a 128 MB budget (two images of the largest size). (Amended below: scaled down to 1280 px and a 24 MiB budget.)

## Alternatives considered

- **Sniff the header in the core, let the host decode.** Smaller, but the host's native decoder would still parse a plugin-chosen file, and a truncated image would pass the check.
- **The four decoder crates directly.** Fewer transitive crates, but four APIs to drive, limit and test, where `image` gives one with limits built in.
- **Trust `Content-Type`.** Servers get it wrong both ways; the bytes decide what is decoded anyway.
- **A shared cache across plugins.** Saves memory for a common URL, but lets one plugin learn by timing what another loaded.

## Consequences

- The renderer never sees image files; the host draws pixels.
- Decoding runs through the `Decoder` port, off the actor thread (see the amendment below).
- `THIRD_PARTY_NOTICES` lists `image` and its decoders.
- Spec §10.5 describes the rules.

## Amendment: pixels to the simulator (NOT-245, T-1112)

The simulator's browser needs the decoded pixels too, over §14.2. Sending raw RGBA inside a JSON message would not fit: a 4096 × 4096 image is 64 MB of pixels, 16 times the 4 MB message limit, and a third more again as base64. Instead the devserver re-encodes the core's RGBA as a PNG (the `image` crate's `png` encoder, the same pinned version) and serves it at `/images/<n>.png?token=<token>`; an `image.ready { plugin, src, width, height, url }` message tells the tab, whose renderer sets the URL on an `<img>`. The core still fetches and decodes; the browser only ever decodes a PNG we wrote from validated pixels, never the plugin's file. The token keeps other web pages from embedding a plugin's images.

## Amendment: decoding off the actor thread (NOT-282, T-1807a)

Profiling (NOT-261) measured 7.2 ms to decode a 1024 px PNG and about 115 ms for a 4096 px one, against a 4 ms budget from core event to host frame (§20). `Images::on_finished` now hands the fetched bytes to a `Decoder` port and returns at once; the outcome comes back to `Images::on_decoded`, which caches it. The real adapter, `ThreadDecoder`, is a fixed pool of 2 worker threads fed in order and shared by every plugin, so however many images wait (a fetch slot frees before its decode, and package images never use one), at most 2 are decoded at once (T-1828; a thread per image let 60 large images take about 4 GiB); `InlineDecoder` decodes on the caller's thread for tests and benches. An image stays loading while it decodes, so it is never fetched twice, and a decode that finishes after its plugin unloaded is dropped.

## Amendment: a cache within the memory budget (NOT-283, T-1807b)

A 128 MB cache alone was more than twice the host's 60 MB budget (§20). The panel is at most 640 pt wide, 1280 px at 2×, so a decoded image is now scaled down (`image::imageops::thumbnail`, on the decoder's thread) until its longer side is at most 1280 px, keeping its aspect ratio; that caps one image at 6.25 MiB of pixels. The cache's budget is 24 MiB, three such images and change, still least recently used first. The 4096 px limit on what may be decoded is unchanged.

## Amendment: the kept size follows the display scale (NOT-341, T-1841)

Windows (300 %) and Linux hosts reach 3×, where a full-width image kept at 1280 px was drawn 1.5× up. The core now keeps decoded images at the widest panel, 640 pt, times the scale of the densest connected display (from `displaysChanged`), held to 1×–3× (2× before the host lists its displays, or for a scale that isn't a number): 1920 px at 3×. The cache's budget stays 24 MiB up to 2× and is three full-size images above it, 42.2 MiB at 3×, still under the host's 60 MB (§20); 4× is not allowed for, since three 2560 px squares (75 MiB) would not fit. Images already cached when the scale changes are kept as decoded rather than decoded again, which would mean fetching them again; a lower scale's smaller budget evicts the least recently used. The Windows and Linux stores (`notcho-hostkit`) keep the 3× budget and macOS's the 2× one, each at least the core's, so no host drops an image the core counts as sent.
