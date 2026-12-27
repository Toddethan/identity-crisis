"""Draws the emotes from scratch, as one strip of square stickers.

Run `python make_emotes.py` in this folder to rebuild emotes.webp. The order here
must match `NAMES` in src/emotes.rs. Needs cairosvg and pillow.
"""
import io

import cairosvg
from PIL import Image

SIDE = 192
INK, PAPER, TEETH = "#12171C", "#F6F4EC", "#FFFFFF"
MASK = "M100 24 C150 24 174 46 174 88 C174 134 140 180 100 180 C60 180 26 134 26 88 C26 46 50 24 100 24 Z"


def line(path, width=9, color=INK):
    return f'<path d="{path}" fill="none" stroke="{color}" stroke-width="{width}" stroke-linecap="round" stroke-linejoin="round"/>'


def shape(path, fill, width=0, color=INK):
    return f'<path d="{path}" fill="{fill}" stroke="{color}" stroke-width="{width}" stroke-linejoin="round"/>'


def dot(x, y, rx, ry=None, fill=INK):
    return f'<ellipse cx="{x}" cy="{y}" rx="{rx}" ry="{ry or rx}" fill="{fill}"/>'


def eye(x, y, size=12):
    return dot(x, y, size, size * 1.25) + dot(x + size * 0.3, y - size * 0.45, size * 0.35, fill=TEETH)


DROP = "M{x} {y} c-13 19 -17 26 -17 34 a17 17 0 0 0 34 0 c0 -8 -4 -15 -17 -34 Z"
HEART = "M{x} {y} c-9 -17 -31 -13 -31 5 c0 16 18 25 31 37 c13 -12 31 -21 31 -37 c0 -18 -22 -22 -31 -5 Z"


def zed(x, y, size):
    path = f"M{x} {y} h{size} l{-size} {size} h{size}"
    return line(path, size * 0.62, PAPER) + line(path, size * 0.3)


# Each one is the mask's color, what's on it, and what sticks out past its edge.
EMOTES = [
    # Ha ha
    ("#F5BE3B",
     line("M50 84 Q66 62 82 84") + line("M118 84 Q134 62 150 84")
     + shape("M54 106 H146 C146 140 126 158 100 158 C74 158 54 140 54 106 Z", INK)
     + shape("M64 106 H136 V113 Q136 119 130 119 H70 Q64 119 64 113 Z", TEETH)
     + shape("M76 146 Q100 122 124 146 Q112 156 100 156 Q88 156 76 146 Z", "#FF7D72"), ""),
    # Hmm
    ("#A98BFA",
     eye(68, 92) + eye(130, 92) + line("M50 72 H84") + line("M112 62 Q130 48 150 62") + line("M76 140 Q96 126 124 134"),
     ""),
    # No way
    ("#F58B3C",
     dot(68, 84, 20, 24, TEETH) + dot(132, 84, 20, 24, TEETH) + dot(68, 86, 8) + dot(132, 86, 8)
     + line("M48 50 Q62 38 80 46", 8) + line("M120 46 Q138 38 152 50", 8) + dot(100, 140, 17, 23), ""),
    # Easy
    ("#2FE38E",
     shape("M36 72 H164 L160 96 Q156 114 136 114 Q114 114 108 94 Q100 86 92 94 Q86 114 64 114 Q44 114 40 96 Z", INK, 6)
     + line("M54 84 L66 98", 6, "#5B6B78") + line("M126 84 L138 98", 6, "#5B6B78")
     + line("M76 138 Q104 154 132 132"), ""),
    # Oh no
    ("#5AA9F7",
     eye(68, 90) + eye(132, 90) + line("M46 70 Q60 66 76 54") + line("M154 70 Q140 66 124 54")
     + line("M72 146 Q100 120 128 146"),
     shape(DROP.format(x=146, y=100), PAPER, 20, PAPER) + shape(DROP.format(x=146, y=100), "#D6F0FF", 6)),
    # Grr
    ("#FF6A5E",
     eye(70, 96, 11) + eye(130, 96, 11) + line("M46 66 L86 84", 11) + line("M154 66 L114 84", 11)
     + shape("M64 126 H136 Q142 126 142 132 V144 Q142 150 136 150 H64 Q58 150 58 144 V132 Q58 126 64 126 Z", TEETH, 7)
     + line("M79 128 V148 M100 128 V148 M121 128 V148", 5), ""),
    # Love it
    ("#F779B4",
     line("M66 128 Q100 164 134 128 Z") + shape("M66 128 Q100 164 134 128 Z", INK),
     shape(HEART.format(x=66, y=68), "#FF3D5A", 6) + shape(HEART.format(x=134, y=68), "#FF3D5A", 6)),
    # Hurry up
    ("#3CC4D4",
     line("M50 92 Q66 106 82 92") + line("M118 92 Q134 106 150 92") + dot(100, 136, 13, 15),
     zed(140, 34, 22) + zed(170, 12, 15)),
]


def draw(color, face, outside):
    # A cut-out sticker: pale edge, then the mask, darker down its right side.
    return f"""<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">
      <clipPath id="right"><path d="M100 0 L108 40 L94 74 L107 112 L96 146 L101 200 H200 V0 Z"/></clipPath>
      <path d="{MASK}" fill="{PAPER}" stroke="{PAPER}" stroke-width="22" stroke-linejoin="round"/>
      {shape(MASK, color, 8)}
      <path d="{MASK}" fill="{INK}" opacity="0.17" clip-path="url(#right)"/>
      {face}{outside}</svg>"""


strip = Image.new("RGBA", (SIDE * len(EMOTES), SIDE))
for i, emote in enumerate(EMOTES):
    png = cairosvg.svg2png(draw(*emote).encode(), output_width=SIDE, output_height=SIDE)
    strip.paste(Image.open(io.BytesIO(png)), (i * SIDE, 0))
strip.save("emotes.webp", quality=90, method=6)
