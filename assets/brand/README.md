# notcho brand kit

The logo is the "live pill": a notch-shaped pill with a status bar and an amber live dot. The wordmark is
lowercase "notcho" in Sora SemiBold, outlined to a path, so no font is needed to show it. Write the name
lowercase in prose too: notcho.

Tagline: **Little apps for the top of your screen.**

## Files

| File                                               | Use it for                                                    |
| -------------------------------------------------- | ------------------------------------------------------------- |
| `notcho-lockup.svg`, `lockup-1280.png`             | Mark + wordmark on dark backgrounds (README header, slides)   |
| `notcho-lockup-light.svg`, `lockup-light-1280.png` | Mark + wordmark on light backgrounds                          |
| `notcho-mark.svg`, `notcho-mark-light.svg`         | The mark alone, on its tile (avatars, small spaces)           |
| `mark-16.png` … `mark-1024.png`                    | The dark mark as PNG; `mark-180.png` is the apple-touch-icon  |
| `notcho-glyph.svg`                                 | The pill without its tile, to place on your own background    |
| `notcho-wordmark.svg`, `notcho-wordmark-light.svg` | The wordmark alone                                            |
| `favicon.svg`, `favicon.ico`                       | Browser tab icon (docs site, simulator)                       |
| `notcho-app-icon.svg`, `app-icon-1024.png`         | Desktop app icon; the macOS AppIcon set is rendered from this |
| `social-preview.png` (1280 × 640)                  | Open Graph / Twitter card and the GitHub social preview       |

Where they're wired in: the README header, the docs site (`website/.vitepress/config.ts`: favicon,
apple-touch-icon, Open Graph and Twitter tags), the simulator's favicon (`apps/simulator/index.html`) and
the macOS app icon (`hosts/macos/NotchoHost/Assets.xcassets/AppIcon.appiconset`), whose 16 to 256 px
PNGs are also the Windows app's icon resource (`hosts/windows/build.rs`).

## Colours

| Name  | Hex       | Role                                                        |
| ----- | --------- | ----------------------------------------------------------- |
| Ink   | `#0B0B0C` | Tile and text on light; the notch itself                    |
| Cream | `#F4F1EA` | Pill and text on dark; light backgrounds                    |
| Amber | `#FFB547` | The live dot (`#E08A12` on light backgrounds, for contrast) |

## Clear space and size

- Keep clear space around the logo of at least half the mark's height (32 units of the 64-unit tile).
- Smallest size: 16 px for the favicon (the mark alone); the lockup no smaller than 24 px tall.

## Don'ts

- Don't recolour, stretch, rotate, outline or add effects (shadows, gradients) to the logo.
- Don't retype the wordmark in another font or set it in capitals.
- Don't use the dark lockup on a light background or the light one on a dark background.
- Don't move the live dot or make it any colour but amber.
- Don't tie the logo to one platform (no Apple, Windows or Linux marks beside it).

## Regenerating

The generator is in `src/`:

1. `outline.py` outlines the wordmark. It needs [fonttools](https://pypi.org/project/fonttools/) and the
   Sora variable font from [google/fonts `ofl/sora`](https://github.com/google/fonts/tree/main/ofl/sora),
   which isn't stored in this repo: `python3 outline.py Sora[wght].ttf out/wordmark-path.txt`. The result is
   kept as `src/wordmark-path.txt`.
2. `svg.py` builds the SVGs from the shapes and `out/wordmark-path.txt`.
3. `raster.swift` renders an SVG to a PNG and `og.swift` draws the social preview from the SVGs. Build
   each with `swiftc` on macOS and run it from this folder:
   `swiftc src/raster.swift -o /tmp/raster && /tmp/raster notcho-mark.svg mark-512.png 512`, and
   `swiftc src/og.swift -o /tmp/og && /tmp/og social-preview.png .`.
4. The macOS AppIcon sizes come from `app-icon-1024.png` with `sips -z <size> <size>`.

## Font credit

The wordmark is drawn from [Sora](https://github.com/sora-xor/sora-font) by the Sora Project Authors,
licensed under the SIL Open Font License 1.1 ([`LICENSE-Sora-OFL.txt`](LICENSE-Sora-OFL.txt)). No font
file is distributed; the wordmark is an outlined path.
