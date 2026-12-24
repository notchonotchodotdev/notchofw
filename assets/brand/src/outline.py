# Outlines "notcho" in Sora SemiBold (600) from the variable font, as one SVG path.
import sys
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.transformPen import TransformPen
src, out = sys.argv[1], sys.argv[2]
font = instantiateVariableFont(TTFont(src), {"wght": 600})
gs, cmap, hmtx = font.getGlyphSet(), font.getBestCmap(), font["hmtx"]
upm = font["head"].unitsPerEm
track = -0.025 * upm
pen = SVGPathPen(gs)
x = 0.0
for ch in "notcho":
    g = cmap[ord(ch)]
    gs[g].draw(TransformPen(pen, (1, 0, 0, -1, x, 0)))  # flip y for SVG
    x += hmtx[g][0] + track
x -= track
os2 = font["OS/2"]
asc, xh = os2.sTypoAscender, getattr(os2, "sxHeight", 0)
# Tight box: from the ascender of t/h down to the baseline.
top = -max(gs[cmap[ord(c)]].width and 0 or 0 for c in "x")  # placeholder, replaced below
from fontTools.pens.boundsPen import BoundsPen
bp = BoundsPen(gs)
xx = 0.0
for ch in "notcho":
    g = cmap[ord(ch)]
    gs[g].draw(TransformPen(bp, (1, 0, 0, -1, xx, 0)))
    xx += hmtx[g][0] + track
xmin, ymin, xmax, ymax = bp.bounds
open(out, "w").write(f'{xmin:.1f} {ymin:.1f} {xmax - xmin:.1f} {ymax - ymin:.1f}\n{pen.getCommands()}\n')
print("bounds", bp.bounds, "upm", upm, "xheight", xh)
