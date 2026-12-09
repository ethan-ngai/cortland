"""Build the inline badge font from the shared SVG with FontTools."""

from pathlib import Path
from xml.etree import ElementTree

from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.reverseContourPen import ReverseContourPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path


assets = Path(__file__).resolve().parents[1] / "crates/cortland-ui/assets"
icon = ElementTree.parse(assets / "icons/explicit.svg")
outline, cutout = next(iter(icon.getroot())).attrib["d"].strip().split("M")[1:]
glyph = TTGlyphPen(None)
# Center the 0.68em badge on the display face's lowercase height with a half-badge inset.
pen = TransformPen(Cu2QuPen(glyph, max_err=1), (34, 0, 0, -34, 340, 604))
parse_path("M" + outline, pen)
parse_path("M" + cutout, ReverseContourPen(pen))

font = FontBuilder(1000, isTTF=True)
family = "Cortland Inline Badge"
font.setupGlyphOrder([".notdef", "explicit"])
font.setupCharacterMap({0xE000: "explicit"})
font.setupGlyf({".notdef": TTGlyphPen(None).glyph(), "explicit": glyph.glyph()})
font.setupHorizontalMetrics({".notdef": (0, 0), "explicit": (1020, 340)})
font.setupHorizontalHeader(ascent=800, descent=-200)
font.setupNameTable({
    "familyName": family,
    "styleName": "Regular",
    "uniqueFontIdentifier": "CortlandInlineBadge-Regular",
    "fullName": family,
    "psName": "CortlandInlineBadge-Regular",
})
font.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
font.setupPost()
# Use a stable OpenType timestamp so rebuilding leaves the asset byte-identical.
font.font["head"].created = font.font["head"].modified = 3_850_000_000
font.font.recalcTimestamp = False
font.save(assets / "fonts/CortlandInlineBadge-Regular.ttf")
