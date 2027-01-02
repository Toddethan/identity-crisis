"""Draws wood.webp, used by the splash screen: wood grain on the left, and on the
right three out-of-focus chips and a soft dot. Needs numpy, scipy and pillow.
"""
import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from scipy.ndimage import gaussian_filter, map_coordinates

rng = np.random.default_rng(3)
S = 512


def grain():
    y, x = np.mgrid[:S, :S].astype(float)
    # Growth rings seen from the side, bent a little by slow noise.
    bend = gaussian_filter(rng.normal(size=(S, S)), (26, 130)) * 900
    rings = gaussian_filter(rng.normal(size=S * 3), 2.2)
    rings = (rings - rings.min()) / np.ptp(rings)
    wide = gaussian_filter(rng.normal(size=S * 3), 17)
    wide = (wide - wide.min()) / np.ptp(wide)
    at = y + bend + S
    dark = 0.62 * map_coordinates(rings, [at], order=1) + 0.38 * map_coordinates(wide, [at], order=1)
    fibres = gaussian_filter(rng.normal(size=(S, S)), (0.7, 22))
    pores = gaussian_filter(rng.normal(size=(S, S)), (0.8, 6))
    dark = np.clip(dark * 1.15 - 0.12 + fibres * 0.9 + np.clip(pores - 0.13, 0, 1) * 2.4, 0, 1)[..., None]
    light, deep = np.array([250, 217, 164.0]), np.array([176, 112, 54.0])
    return Image.fromarray(np.clip(light * (1 - dark) + deep * dark, 0, 255).astype("uint8")).convert("RGBA")


def blurred(wood, turn):
    """A chip right in front of the camera."""
    mask = Image.new("L", (256, 256))
    spots = [(46, 112), (118, 102), (204, 106), (222, 121), (206, 130), (216, 146), (128, 156), (62, 150), (36, 138), (54, 126)]
    ImageDraw.Draw(mask).polygon([(a + int(rng.integers(-7, 8)), b + int(rng.integers(-7, 8))) for a, b in spots], fill=255)
    chip = wood.crop((turn * 100, 60, turn * 100 + 256, 316))
    shade = Image.linear_gradient("L").point(lambda v: 255 - v // 2)
    chip = Image.composite(chip, Image.new("RGBA", chip.size, (96, 56, 24, 255)), shade)
    # Blurred with its own color spread out past the edge, so no dark rim shows.
    soft = mask.filter(ImageFilter.GaussianBlur(13))
    chip = chip.filter(ImageFilter.GaussianBlur(9))
    chip.putalpha(soft)
    return chip


sheet = Image.new("RGBA", (S * 2, S))
wood = grain()
sheet.paste(wood, (0, 0))
for i in range(3):
    sheet.paste(blurred(wood, i), (S + 256 * (i % 2), 256 * (i // 2)))
y, x = np.mgrid[:256, :256] - 127.5
dot = np.clip(1 - np.hypot(x, y) / 124, 0, 1) ** 2.2
sheet.paste(Image.fromarray(np.dstack([np.full((256, 256, 3), 255, "uint8"), (dot * 255).astype("uint8")])), (S + 256, 256))
sheet.save("wood.webp", quality=88, method=6, exact=True)
