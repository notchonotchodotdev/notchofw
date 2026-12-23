# 0011. Remote images decoded in the core with the `image` crate

- **Status:** Accepted
- **Date:** 2026-12-23
- **Ticket:** NOT-88 (T-904)

## Context

`Image.src` may be an `https:` URL (spec §10.5). The file comes from any server a plugin may reach, so it is hostile input: it may lie about its type (an SVG served as `image/png`), claim a 10,000 × 10,000 canvas to exhaust memory, or be cut short. Only PNG, JPEG, GIF (first frame) and WebP are allowed, at most 4096 px a side. Native decoders (ImageIO on macOS) are a large attack surface the renderer should not expose to plugin-chosen files.

## Decision

We will fetch remote images through the core's `Fetcher`, as the plugin's own `fetch`, and decode them in the core with `image` 0.25, pinned, with default features off and only `png`, `jpeg`, `gif` and `webp` (pure Rust: `png`, `zune-jpeg`, `gif`, `image-webp`). The format is guessed from the bytes and must be one of the four; `Content-Type` is ignored. The reader's limits cap each side at 4096 px, which it checks against the header before allocating. Anything that fails to decode, a truncated file included, is malformed. The result is 8-bit RGBA, which is what the renderer gets. Decoded images are kept in an LRU cache per plugin and URL with a 128 MB budget (two images of the largest size).

## Alternatives considered

- **Sniff the header in the core, let the host decode.** Smaller, but the host's native decoder would still parse a plugin-chosen file, and a truncated image would pass the check.
- **The four decoder crates directly.** Fewer transitive crates, but four APIs to drive, limit and test, where `image` gives one with limits built in.
- **Trust `Content-Type`.** Servers get it wrong both ways; the bytes decide what is decoded anyway.
- **A shared cache across plugins.** Saves memory for a common URL, but lets one plugin learn by timing what another loaded.

## Consequences

- The renderer never sees image files; the host draws pixels.
- Decoding runs where `Images::on_finished` is called; until the fetcher is wired into the actor (NOT-231) that is the caller's thread, and a large image takes tens of milliseconds.
- `THIRD_PARTY_NOTICES` lists `image` and its decoders.
- Spec §10.5 describes the rules.

## Amendment: pixels to the simulator (NOT-245, T-1112)

The simulator's browser needs the decoded pixels too, over §14.2. Sending raw RGBA inside a JSON message would not fit: a 4096 × 4096 image is 64 MB of pixels, 16 times the 4 MB message limit, and a third more again as base64. Instead the devserver re-encodes the core's RGBA as a PNG (the `image` crate's `png` encoder, the same pinned version) and serves it at `/images/<n>.png?token=<token>`; an `image.ready { plugin, src, width, height, url }` message tells the tab, whose renderer sets the URL on an `<img>`. The core still fetches and decodes; the browser only ever decodes a PNG we wrote from validated pixels, never the plugin's file. The token keeps other web pages from embedding a plugin's images.
