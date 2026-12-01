"""Draw the prototype sprites and pack PixiJS sprite sheets."""

import argparse
import json
from dataclasses import dataclass
from pathlib import Path

from PIL import Image, ImageDraw, PngImagePlugin


INK = "#26313A"
PAPER = "#FAFAF7"
BLUE = "#DDE7EF"
BLUE_SHADE = "#ACC3D4"
TEAL = "#C8E5DC"
TEAL_SHADE = "#87BBAC"
YELLOW = "#F2D88D"
GOLD = "#D69A48"
RED = "#E9A7A9"
ATLAS_SIZE = 1024
EXTRUSION = 2
SCALE = 2
DRAW_SCALE = 6
OUTPUT = Path(__file__).resolve().parents[1] / "client" / "public" / "textures"


class Drawing:
    """Use logical game pixels while drawing at a higher sampling resolution."""

    def __init__(self, width, height):
        self.size = (width * SCALE, height * SCALE)
        self.image = Image.new("RGBA", (width * DRAW_SCALE, height * DRAW_SCALE))
        self.draw = ImageDraw.Draw(self.image)

    @staticmethod
    def coords(values):
        return tuple(round(value * DRAW_SCALE) for value in values)

    def rect(self, box, fill, radius=0, outline=None, stroke=1):
        self.draw.rounded_rectangle(
            self.coords(box), radius * DRAW_SCALE, fill, outline, round(stroke * DRAW_SCALE)
        )

    def oval(self, box, fill, outline=None, stroke=1):
        self.draw.ellipse(self.coords(box), fill, outline, round(stroke * DRAW_SCALE))

    def line(self, points, fill, stroke=1):
        self.draw.line(
            [self.coords(point) for point in points], fill, round(stroke * DRAW_SCALE), "curve"
        )

    def polygon(self, points, fill, outline=None, stroke=1):
        self.draw.polygon(
            [self.coords(point) for point in points], fill, outline, round(stroke * DRAW_SCALE)
        )

    def finish(self):
        return self.image.resize(self.size, Image.Resampling.LANCZOS)


@dataclass
class Frame:
    image: Image.Image
    anchor: tuple[float, float]


class Sheet:
    def __init__(self, name):
        self.name = name
        self.frames = {}
        self.animations = {}
        self.timing = {}

    def add(self, key, art, anchor=(0.5, 1)):
        if key in self.frames:
            raise ValueError(f"Duplicate texture: {key}")
        self.frames[key] = Frame(art.finish(), anchor)

    def animate(self, key, drawings, durations, loop, anchor=(0.5, 1)):
        if key in self.animations or len(drawings) != len(durations):
            raise ValueError(f"Invalid animation: {key}")
        names = [f"{key}.{index}" for index in range(len(drawings))]
        for name, art in zip(names, drawings, strict=True):
            self.add(name, art, anchor)
        self.animations[key] = names
        self.timing[key] = {"durationsMs": durations, "loop": loop}

    def write(self, folder):
        image = Image.new("RGBA", (ATLAS_SIZE, ATLAS_SIZE))
        frames = {}
        x = y = row_height = 0
        for key, frame in self.frames.items():
            padded = extrude(frame.image)
            if x + padded.width > ATLAS_SIZE:
                x, y, row_height = 0, y + row_height + EXTRUSION, 0
            if y + padded.height > ATLAS_SIZE:
                raise ValueError(f"{self.name} exceeds {ATLAS_SIZE} pixels")
            image.paste(padded, (x, y))
            frames[key] = {
                "frame": {
                    "x": x + EXTRUSION,
                    "y": y + EXTRUSION,
                    "w": frame.image.width,
                    "h": frame.image.height,
                },
                "rotated": False,
                "trimmed": False,
                "anchor": dict(zip(("x", "y"), frame.anchor, strict=True)),
            }
            x += padded.width + EXTRUSION
            row_height = max(row_height, padded.height)

        png_metadata = PngImagePlugin.PngInfo()
        png_metadata.add(b"sRGB", b"\x00")
        image.save(folder / f"{self.name}.png", pnginfo=png_metadata, optimize=True)
        metadata = {
            "frames": frames,
            "animations": self.animations,
            "meta": {
                "image": f"{self.name}.png",
                "format": "RGBA8888",
                "size": {"w": ATLAS_SIZE, "h": ATLAS_SIZE},
                "scale": str(SCALE),
                "extrude": EXTRUSION,
                "animationTiming": self.timing,
            },
        }
        (folder / f"{self.name}.json").write_text(json.dumps(metadata, indent=2) + "\n")


def extrude(image):
    """Extend the nearest source pixel on all four edges and corners."""
    width, height = image.size
    padded = Image.new("RGBA", (width + 2 * EXTRUSION, height + 2 * EXTRUSION))
    x_bands = (
        (0, 1, 0, EXTRUSION),
        (0, width, EXTRUSION, width),
        (width - 1, width, width + EXTRUSION, EXTRUSION),
    )
    y_bands = (
        (0, 1, 0, EXTRUSION),
        (0, height, EXTRUSION, height),
        (height - 1, height, height + EXTRUSION, EXTRUSION),
    )
    for left, right, x, band_width in x_bands:
        for top, bottom, y, band_height in y_bands:
            strip = image.crop((left, top, right, bottom))
            padded.paste(strip.resize((band_width, band_height), Image.Resampling.NEAREST), (x, y))
    return padded


@dataclass(frozen=True)
class Pose:
    bounce: int = 0
    lean: int = 0
    front: tuple[int, int] = (0, 0)
    rear: tuple[int, int] = (0, 0)
    swing: int = 0


IDLE = (Pose(), Pose(bounce=1))
RUN = (
    Pose(1, 2, (9, 0), (-9, 2), -5),
    Pose(2, 2, (5, 0), (-8, 5), -4),
    Pose(0, 2, (1, 1), (-3, 7), -2),
    Pose(1, 3, (-7, 2), (9, 0), 5),
    Pose(2, 2, (-6, 5), (6, 0), 4),
    Pose(0, 2, (-3, 7), (2, 0), 2),
)
JUMP = (
    Pose(0, 2, (5, 8), (-5, 3), -5),
    Pose(0, -1, (2, 2), (-1, 6), 4),
)


def boot(art, hip, foot, width, fill):
    joint = ((hip[0] + foot[0]) / 2, (hip[1] + foot[1]) / 2)
    art.line([hip, joint, foot], INK, width / 2)
    art.line([hip, joint, foot], fill, width / 2 - 1.8)
    x, y = foot
    art.rect((x - width / 2, y - width / 3, x + width / 2 + 1, y + 2), fill, 2, INK, 1.3)
    art.line([(x + 1, y - 1), (x + width / 2 - 1, y - 1)], PAPER, 0.7)


def heavy(pose, brace=False):
    art = Drawing(64, 80)
    x, y = pose.lean, pose.bounce
    rear_x, rear_y = pose.rear
    front_x, front_y = pose.front
    boot(art, (22 + x, 64 + y), (22 + rear_x, 76 - rear_y), 12, BLUE_SHADE)
    boot(art, (39 + x, 65 + y), (39 + front_x, 76 - front_y), 13, BLUE)

    # A flat rail puts the contact surface 64 logical pixels above the feet.
    art.rect((10 + x, 15 + y, 51 + x, 67 + y), BLUE_SHADE, 9, INK, 1.8)
    art.rect((15 + x, 15 + y, 52 + x, 61 + y), BLUE, 8, INK, 1.8)
    art.rect((20 + x, 29 + y, 48 + x, 47 + y), PAPER, 5, INK, 1.5)
    art.oval((30 + x, 35 + y, 34 + x, 41 + y), INK)
    art.oval((41 + x, 35 + y, 45 + x, 41 + y), INK)
    art.line([(23 + x, 53 + y), (31 + x, 53 + y)], TEAL_SHADE, 2)
    art.line([(23 + x, 56 + y), (31 + x, 56 + y)], TEAL_SHADE, 2)
    rail = (8, 16, 56, 26) if brace else (13 + x, 12 + y, 52 + x, 22 + y)
    left, top, right, _ = rail
    art.rect(rail, YELLOW if brace else BLUE, 3, INK, 1.8)
    art.line([(left + 4, top + 3), (right - 4, top + 3)], PAPER, 1)
    art.oval((left + 4, top + 5, left + 7, top + 8), INK)
    art.oval((right - 7, top + 5, right - 4, top + 8), INK)

    arm_y = 52 + y + pose.swing
    art.rect((44 + x, arm_y, 58 + x, arm_y + 12), BLUE_SHADE, 4, INK, 1.5)
    art.line([(46 + x, arm_y + 3), (53 + x, arm_y + 3)], PAPER, 1)
    if brace:
        art.line([(5, 75), (12, 75), (15, 72)], GOLD, 1.5)
        art.line([(51, 72), (54, 75), (62, 75)], GOLD, 1.5)
    return art


def light(pose, dash=False):
    art = Drawing(40, 56)
    x, y = pose.lean, pose.bounce
    rear_x, rear_y = pose.rear
    front_x, front_y = pose.front
    boot(art, (15 + x, 41 + y), (15 + rear_x, 52 - rear_y), 7, TEAL_SHADE)
    boot(art, (23 + x, 42 + y), (23 + front_x, 52 - front_y), 8, TEAL)

    if dash:
        art.line([(2, 18), (13, 18)], TEAL_SHADE, 1.7)
        art.line([(1, 39), (10, 39)], TEAL_SHADE, 1.2)
    art.polygon(
        [(14 + x, 38 + y), (4, 34 + y - pose.swing), (7, 42 + y), (17 + x, 42 + y)],
        RED, INK, 1.3,
    )
    art.rect((10 + x, 24 + y, 29 + x, 46 + y), TEAL_SHADE, 6, INK, 1.5)
    art.polygon([(18 + x, 16 + y), (13 + x, 7 + y), (23 + x, 10 + y)], TEAL, INK, 1.4)
    art.rect((8 + x, 13 + y, 33 + x, 37 + y), TEAL, 8, INK, 1.5)
    art.rect((15 + x, 19 + y, 34 + x, 31 + y), PAPER, 4, INK, 1.3)
    art.oval((22 + x, 22 + y, 24.5 + x, 27 + y), INK)
    art.oval((29 + x, 22 + y, 31.5 + x, 27 + y), INK)
    art.line([(13 + x, 36 + y), (24 + x, 40 + y), (31 + x, 36 + y)], RED, 2.3)
    return art


def character_sheet():
    sheet = Sheet("characters")
    for name, draw in (("heavy", heavy), ("light", light)):
        key = f"character.{name}"
        sheet.animate(f"{key}.idle", [draw(pose) for pose in IDLE], [540, 460], True)
        sheet.animate(f"{key}.run", [draw(pose) for pose in RUN], [90] * len(RUN), True)
        sheet.animate(f"{key}.jump", [draw(pose) for pose in JUMP], [120, 120], False)
    sheet.animate(
        "character.heavy.brace",
        [heavy(Pose(2, 0, (6, 0), (-6, 0)), True), heavy(Pose(3, 0, (8, 0), (-8, 0)), True)],
        [100, 1900],
        False,
    )
    sheet.animate(
        "character.light.dash",
        [light(Pose(0, 3, (3, 9), (-5, 4), 4), True),
         light(Pose(1, 4, (1, 6), (-7, 5), 6), True)],
        [55, 85],
        False,
    )
    return sheet


def spawn():
    art = Drawing(40, 8)
    art.rect((1, 1, 39, 7), TEAL, 2, INK)
    for x in (8, 20, 32):
        art.line([(x - 2, 5.5), (x, 3.5), (x + 2, 5.5)], INK, 0.9)
    return art


def goal():
    art = Drawing(40, 60)
    art.rect((4, 17, 36, 59), TEAL, 7, INK, 1.5)
    art.rect((9, 22, 31, 58), PAPER, 6, INK, 1.2)
    art.line([(9, 53), (31, 53)], TEAL_SHADE, 1.3)
    art.line([(15, 45), (21, 45), (21, 33)], GOLD, 1.7)
    art.line([(18, 36), (21, 33), (24, 36)], GOLD, 1.7)
    art.line([(8, 18), (8, 2)], INK, 1.6)
    art.polygon([(8, 2), (30, 2), (26, 7), (30, 12), (8, 12)], YELLOW, INK, 1.2)
    art.polygon([(18, 4), (21, 7), (18, 10), (15, 7)], PAPER, INK, 0.8)
    art.rect((2, 55, 38, 59), TEAL_SHADE, 1, INK, 1.2)
    return art


def coin(half_width, glint_x):
    art = Drawing(20, 20)
    art.oval((10 - half_width, 1, 10 + half_width, 19), GOLD, INK, 1.1)
    art.oval((11 - half_width, 1, 10 + half_width, 17), YELLOW, INK, 0.8)
    if half_width > 3:
        art.polygon(
            [(glint_x, 4), (glint_x + half_width / 2, 9), (glint_x, 14),
             (glint_x - half_width / 2, 9)], PAPER, GOLD, 0.8,
        )
    else:
        art.line([(10, 4), (10, 14)], PAPER, 1)
    return art


def shop(open_for_sale):
    art = Drawing(40, 40)
    art.rect((6, 14, 34, 38), BLUE, 3, INK, 1.4)
    art.rect((10, 19, 30, 32), PAPER if open_for_sale else BLUE_SHADE, 1, INK, 1.1)
    if open_for_sale:
        art.oval((17, 21, 23, 27), YELLOW, GOLD, 1)
        art.line([(15, 29), (25, 29)], TEAL_SHADE, 1)
    else:
        for y in (22, 25, 28):
            art.line([(11, y), (29, y)], INK, 0.8)
        art.rect((16, 24, 24, 30), PAPER, 1, INK, 1)
        art.line([(18, 27), (22, 27)], INK, 1)
    art.rect((3, 32, 37, 38), TEAL, 2, INK, 1.3)
    art.polygon([(9, 4), (31, 4), (38, 15), (2, 15)], TEAL, INK, 1.4)
    for left, right, inset in ((10, 17, 2), (23, 30, -2)):
        art.polygon([(left + inset, 5), (right + inset, 5), (right, 14), (left, 14)], PAPER)
    art.rect((2, 14, 38, 17), TEAL_SHADE, 1.5, INK, 1.0)
    return art


def switch(down):
    art = Drawing(40, 10)
    art.rect((1, 5, 39, 9), BLUE_SHADE, 1.5, INK, 1)
    y = 3 if down else 0.75
    art.rect((7, y, 33, 6.5), TEAL if down else YELLOW, 2, INK, 1)
    art.line([(15, y + 2), (25, y + 2)], INK, 0.8)
    return art


def icon(kind):
    art = Drawing(24, 24)
    color = {"jump": YELLOW, "brace": BLUE, "dash": TEAL}[kind]
    art.rect((1.5, 1.5, 22.5, 22.5), color, 5, INK, 1.4)
    if kind == "jump":
        art.polygon([(12, 5), (17, 11), (14, 11), (14, 17), (10, 17), (10, 11), (7, 11)],
                    PAPER, INK, 1.1)
        art.line([(8, 19), (16, 19)], INK, 1)
    elif kind == "brace":
        art.rect((5, 6, 19, 10), PAPER, 1, INK, 1.1)
        art.line([(10, 10), (8, 17), (5, 17)], INK, 1.9)
        art.line([(14, 10), (16, 17), (19, 17)], INK, 1.9)
    else:
        art.polygon([(12, 6), (19, 12), (12, 18), (12, 14), (7, 14), (7, 10), (12, 10)],
                    PAPER, INK, 1.1)
        art.line([(4, 8), (8, 8)], INK, 0.9)
        art.line([(4, 16), (8, 16)], INK, 0.9)
    return art


def props_sheet():
    sheet = Sheet("props")
    sheet.add("spawn", spawn())
    sheet.add("goal", goal())
    sheet.animate("coin", [coin(w, x) for w, x in ((8, 10), (5, 11), (2.25, 10), (5, 9))],
                  [160, 100, 90, 100], True, (0.5, 0.5))
    sheet.add("shop.open", shop(True))
    sheet.add("shop.sold_out", shop(False))
    sheet.add("switch.up", switch(False))
    sheet.add("switch.down", switch(True))
    sheet.add("item.jump_boost", icon("jump"), (0.5, 0.5))
    sheet.add("ability.brace", icon("brace"), (0.5, 0.5))
    sheet.add("ability.air_dash", icon("dash"), (0.5, 0.5))
    return sheet


def terrain_sheet():
    sheet = Sheet("terrain")
    ground = Drawing(40, 40)
    ground.rect((0, 0, 40, 40), BLUE)
    for x, y in ((7, 11), (27, 5), (18, 24), (36, 31), (5, 35)):
        ground.oval((x, y, x + 1.5, y + 1.5), BLUE_SHADE)
    sheet.add("ground.fill", ground, (0, 0))

    edge = Drawing(40, 8)
    edge.rect((0, 0, 40, 8), BLUE)
    edge.rect((0, 0, 40, 2), INK)
    edge.rect((0, 2, 40, 4), PAPER)
    edge.line([(0, 6), (40, 6)], BLUE_SHADE)
    sheet.add("ground.edge", edge, (0, 0))

    platform = Drawing(40, 20)
    platform.rect((0, 0, 40, 20), TEAL)
    platform.rect((0, 0, 40, 2), INK)
    platform.rect((0, 2, 40, 4), PAPER)
    platform.rect((0, 16, 40, 20), TEAL_SHADE)
    for x in (10, 30):
        platform.polygon([(x - 4, 8), (x, 5), (x + 4, 8), (x + 4, 12),
                          (x, 15), (x - 4, 12)], PAPER, INK, 1)
        platform.oval((x - 1.2, 9, x + 1.2, 11.4), INK)
    sheet.add("platform", platform, (0, 0))

    warning = Drawing(40, 8)
    warning.rect((0, 0, 40, 8), PAPER)
    for x in range(-8, 40, 8):
        warning.polygon([(x, 7), (x + 4, 7), (x + 10, 1), (x + 6, 1)], RED)
    warning.line([(0, 1), (40, 1)], INK, 1)
    warning.line([(0, 7), (40, 7)], INK, 1)
    sheet.add("ledge.warning", warning, (0, 0))
    return sheet


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=OUTPUT)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    for sheet in (character_sheet(), props_sheet(), terrain_sheet()):
        sheet.write(args.output)


if __name__ == "__main__":
    main()
