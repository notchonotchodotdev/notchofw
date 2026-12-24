# Polished option 3 ("the live pill") and a drawn lowercase wordmark, as plain SVG shapes.
DARK, CREAM, AMBER = '#0B0B0C', '#F4F1EA', '#FFB547'
def glyph(fg, ac, cut):
    return (f'<rect x="6" y="22" width="52" height="20" rx="10" fill="{fg}"/>'
            f'<rect x="14" y="30.25" width="22" height="3.5" rx="1.75" fill="{cut}"/>'
            f'<circle cx="47.5" cy="32" r="6.4" fill="{ac}" fill-opacity="0.22"/>'
            f'<circle cx="47.5" cy="32" r="3.9" fill="{ac}"/>')
def mark(dark=True, tile=True, size=None):
    fg, ac, bg = (CREAM, AMBER, DARK) if dark else (DARK, '#E08A12', CREAM)
    t = (f'<rect width="64" height="64" rx="14" fill="{bg}"/>' if dark else f'<rect x="0.5" y="0.5" width="63" height="63" rx="13.5" fill="{bg}" stroke="#D8D2C6" stroke-width="1"/>') if tile else ''
    s = f' width="{size}" height="{size}"' if size else ''
    # Without a tile the bar inside the pill is cut to transparent-looking background colour.
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"{s} role="img" aria-label="notcho">{t}{glyph(fg, ac, bg)}</svg>'
# Wordmark: "notcho" in Sora SemiBold, outlined (out/wordmark-path.txt from outline.py).
_box, _path = open('out/wordmark-path.txt').read().split('\n', 1)
BX, BY, BW, BH = (float(v) for v in _box.split())
WPATH = _path.strip()
def wordmark(color, height=None):
    s = f' height="{height}" width="{height * BW / BH:.1f}"' if height else ''
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{BX} {BY} {BW} {BH}"{s} role="img" aria-label="notcho">'
            f'<path fill="{color}" d="{WPATH}"/></svg>'), BW
def lockup(dark=True):
    fg, ac, bg = (CREAM, AMBER, DARK) if dark else (DARK, '#E08A12', CREAM)
    sc = 34 / BH          # wordmark 34 units tall beside the 64-unit mark
    W = 64 + 20 + BW * sc
    tile = (f'<rect width="64" height="64" rx="14" fill="{bg}"/>' if dark else
            f'<rect x="0.5" y="0.5" width="63" height="63" rx="13.5" fill="{bg}" stroke="#D8D2C6" stroke-width="1"/>')
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W:.1f} 64" role="img" aria-label="notcho">'
            + tile + glyph(fg, ac, bg)
            + f'<g transform="translate({84 - BX * sc:.2f} {15 - BY * sc:.2f}) scale({sc:.5f})"><path fill="{CREAM if dark else DARK}" d="{WPATH}"/></g></svg>')
files = {
 'notcho-mark.svg': mark(True), 'notcho-mark-light.svg': mark(False),
 'notcho-glyph.svg': mark(True, tile=False).replace(f'fill="{DARK}"', 'fill="#0B0B0C"'),
 'notcho-wordmark.svg': wordmark(DARK)[0], 'notcho-wordmark-light.svg': wordmark(CREAM)[0],
 'notcho-lockup.svg': lockup(True), 'notcho-lockup-light.svg': lockup(False),
 'favicon.svg': mark(True),
}
for n, c in files.items():
    open(f'out/{n}', 'w').write(c + '\n')
print(sorted(files))
