#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
"""
Generate authentic BeOS/Haiku 3D HVIF vector icons for RenkuShell:
  1. Control Center: 3D isometric brushed-metal control deck with BeOS cobalt
     blue and warm gold slider channels and glossy cylindrical slider knobs.
  2. Notification Center: 3D sculpted glossy BeOS golden bell with bronze
     interior mouth, gleaming brass clapper, curved specular highlight, and
     crisp dark BeOS outline.

Writes:
  - packaging/RenkuControlCenter.rdef
  - packaging/RenkuNotificationCenter.rdef
  - packaging/RenkuShellTray.rdef
  - tray/RenkuShellIcons.h (embedded byte arrays for BIconUtils::GetVectorIcon)
"""

from __future__ import annotations

import math
import pathlib
import re
import struct
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

STYLE_SOLID_RGBA = 1
STYLE_GRADIENT = 2
STYLE_SOLID_RGB = 3

GRAD_LINEAR = 0
GRAD_CIRCULAR = 1

GRAD_FLAG_TRANSFORM = 1 << 1
GRAD_FLAG_NO_ALPHA = 1 << 2

PATH_FLAG_CLOSED = 1 << 1
PATH_FLAG_NO_CURVES = 1 << 3

SHAPE_TYPE_PATH_SOURCE = 10
SHAPE_FLAG_HINTING = 1 << 2
SHAPE_FLAG_HAS_TRANSFORMERS = 1 << 4

TRANSFORMER_STROKE = 23


def encode_coord(val: float) -> bytes:
    val = max(-128.0, min(192.0, float(val)))
    if int(round(val * 100.0)) == int(val) * 100 and -32.0 <= val <= 95.0:
        return bytes([int(val) + 32])
    raw = int(round((val + 128.0) * 102.0))
    raw = max(0, min(0x7FFF, raw)) | 0x8000
    return bytes([(raw >> 8) & 0xFF, raw & 0xFF])


def encode_float24(val: float) -> bytes:
    if val == 0.0:
        return b"\x00\x00\x00"
    bits = struct.unpack("<I", struct.pack("<f", float(val)))[0]
    sign = (bits & 0x80000000) >> 31
    exp = ((bits & 0x7F800000) >> 23) - 127
    mant = bits & 0x007FFFFF
    if exp >= 32 or exp < -32:
        return b"\x00\x00\x00"
    short = (sign << 23) | ((exp + 32) << 17) | (mant >> 6)
    return bytes([(short >> 16) & 0xFF, (short >> 8) & 0xFF, short & 0xFF])


class HvifBuilder:
    def __init__(self) -> None:
        self.styles: list[bytes] = []
        self.paths: list[bytes] = []
        self.shapes: list[bytes] = []

    def solid(self, r: int, g: int, b: int, a: int = 255) -> int:
        if a == 255:
            data = bytes([STYLE_SOLID_RGB, r, g, b])
        else:
            data = bytes([STYLE_SOLID_RGBA, r, g, b, a])
        self.styles.append(data)
        return len(self.styles) - 1

    def linear_gradient(
        self,
        x0: float,
        y0: float,
        x1: float,
        y1: float,
        stops: list[tuple[float, tuple[int, int, int, int]]],
    ) -> int:
        tx = (x0 + x1) * 0.5
        ty = (y0 + y1) * 0.5
        dx = (x1 - x0) / 128.0
        dy = (y1 - y0) / 128.0
        matrix = [dx, dy, -dy, dx, tx, ty]
        return self._gradient(GRAD_LINEAR, matrix, stops)

    def radial_gradient(
        self,
        cx: float,
        cy: float,
        rx: float,
        ry: float,
        stops: list[tuple[float, tuple[int, int, int, int]]],
    ) -> int:
        matrix = [rx / 64.0, 0.0, 0.0, ry / 64.0, cx, cy]
        return self._gradient(GRAD_CIRCULAR, matrix, stops)

    def _gradient(
        self,
        gtype: int,
        matrix: list[float],
        stops: list[tuple[float, tuple[int, int, int, int]]],
    ) -> int:
        has_alpha = any(c[3] < 255 for _, c in stops)
        flags = GRAD_FLAG_TRANSFORM | (0 if has_alpha else GRAD_FLAG_NO_ALPHA)
        out = bytearray([STYLE_GRADIENT, gtype, flags, len(stops)])
        for m in matrix:
            out.extend(encode_float24(m))
        for offset, (r, g, b, a) in stops:
            off_byte = max(0, min(255, int(round(offset * 255.0))))
            out.append(off_byte)
            if has_alpha:
                out.extend([r, g, b, a])
            else:
                out.extend([r, g, b])
        self.styles.append(bytes(out))
        return len(self.styles) - 1

    def polygon(self, pts: list[tuple[float, float]], closed: bool = True) -> int:
        flags = PATH_FLAG_NO_CURVES | (PATH_FLAG_CLOSED if closed else 0)
        out = bytearray([flags, len(pts)])
        for x, y in pts:
            out.extend(encode_coord(x))
            out.extend(encode_coord(y))
        self.paths.append(bytes(out))
        return len(self.paths) - 1

    def bezier(
        self,
        nodes: list[tuple[float, float, float, float, float, float]],
        closed: bool = True,
    ) -> int:
        """Each node is (x, y, x_in, y_in, x_out, y_out)."""
        flags = PATH_FLAG_CLOSED if closed else 0
        out = bytearray([flags, len(nodes)])
        for x, y, xi, yi, xo, yo in nodes:
            out.extend(encode_coord(x))
            out.extend(encode_coord(y))
            out.extend(encode_coord(xi))
            out.extend(encode_coord(yi))
            out.extend(encode_coord(xo))
            out.extend(encode_coord(yo))
        self.paths.append(bytes(out))
        return len(self.paths) - 1

    def ellipse(self, cx: float, cy: float, rx: float, ry: float, tilt_deg: float = 0.0) -> int:
        k = 0.55228475
        rad = math.radians(tilt_deg)
        ca, sa = math.cos(rad), math.sin(rad)

        def xf(lx: float, ly: float) -> tuple[float, float]:
            return (cx + lx * ca - ly * sa, cy + lx * sa + ly * ca)

        raw = [
            ((0, -ry), (-rx * k, -ry), (rx * k, -ry)),
            ((rx, 0), (rx, -ry * k), (rx, ry * k)),
            ((0, ry), (rx * k, ry), (-rx * k, ry)),
            ((-rx, 0), (-rx, ry * k), (-rx, -ry * k)),
        ]
        nodes = []
        for p, pin, pout in raw:
            x, y = xf(*p)
            xi, yi = xf(*pin)
            xo, yo = xf(*pout)
            nodes.append((x, y, xi, yi, xo, yo))
        return self.bezier(nodes, closed=True)

    def fill(self, style_idx: int, path_indices: list[int], hinting: bool = False) -> None:
        flags = SHAPE_FLAG_HINTING if hinting else 0
        out = bytearray([SHAPE_TYPE_PATH_SOURCE, style_idx, len(path_indices)])
        out.extend(path_indices)
        out.append(flags)
        self.shapes.append(bytes(out))

    def stroke(
        self,
        style_idx: int,
        path_indices: list[int],
        width: float = 2.0,
        round_caps: bool = True,
    ) -> None:
        flags = SHAPE_FLAG_HAS_TRANSFORMERS
        out = bytearray([SHAPE_TYPE_PATH_SOURCE, style_idx, len(path_indices)])
        out.extend(path_indices)
        out.append(flags)
        out.append(1)  # transformer count
        w_byte = max(0, min(255, int(round(width)) + 128))
        # AGG line_cap_e: butt=0, square=1, round=2; line_join_e: miter=0, round=2
        line_opts = 0x22 if round_caps else 0x00
        out.extend([TRANSFORMER_STROKE, w_byte, line_opts, 4])
        self.shapes.append(bytes(out))

    def build(self) -> bytes:
        out = bytearray(b"ncif")
        out.append(len(self.styles))
        for s in self.styles:
            out.extend(s)
        out.append(len(self.paths))
        for p in self.paths:
            out.extend(p)
        out.append(len(self.shapes))
        for sh in self.shapes:
            out.extend(sh)
        return bytes(out)


def build_control_center_icon() -> bytes:
    """
    Authentic BeOS/Haiku 3D isometric mixer/control deck icon:
    - Soft translucent ground shadow
    - 3D isometric metallic silver panel slab with slate-blue extruded sides
    - Recessed glossy BeOS Cobalt Blue top slider + BeOS Gold bottom slider
    - Two sculpted 3D glossy pearl-white cylindrical knobs (right / left)
    - Crisp dark BeOS contour outline
    """
    b = HvifBuilder()

    # Palette & gradients
    s_shadow = b.radial_gradient(
        33.0,
        46.0,
        30.0,
        16.0,
        [(0.0, (0, 0, 0, 125)), (0.72, (0, 0, 0, 52)), (1.0, (0, 0, 0, 0))],
    )
    s_outline = b.solid(24, 30, 38)
    s_top_deck = b.linear_gradient(
        10.0,
        14.0,
        54.0,
        42.0,
        [
            (0.0, (252, 254, 255, 255)),
            (0.55, (224, 232, 240, 255)),
            (1.0, (186, 198, 212, 255)),
        ],
    )
    s_left_wall = b.linear_gradient(
        6.0,
        36.0,
        36.0,
        56.0,
        [(0.0, (142, 160, 180, 255)), (1.0, (96, 114, 134, 255))],
    )
    s_right_wall = b.linear_gradient(
        36.0,
        44.0,
        58.0,
        38.0,
        [(0.0, (78, 96, 116, 255)), (1.0, (52, 66, 84, 255))],
    )
    s_deck_hilite = b.solid(255, 255, 255, 190)

    s_groove = b.solid(46, 56, 68)
    s_blue_bar = b.linear_gradient(
        16.0,
        24.0,
        46.0,
        18.0,
        [(0.0, (30, 108, 214, 255)), (0.6, (72, 158, 255, 255)), (1.0, (130, 198, 255, 255))],
    )
    s_gold_bar = b.linear_gradient(
        22.0,
        39.0,
        50.0,
        29.0,
        [(0.0, (224, 132, 0, 255)), (0.55, (255, 196, 16, 255)), (1.0, (255, 234, 120, 255))],
    )

    s_knob_side_blue = b.linear_gradient(
        34.0,
        18.0,
        50.0,
        24.0,
        [(0.0, (176, 194, 212, 255)), (1.0, (88, 108, 130, 255))],
    )
    s_knob_top = b.radial_gradient(
        39.0,
        15.0,
        9.0,
        6.0,
        [(0.0, (255, 255, 255, 255)), (0.65, (236, 242, 248, 255)), (1.0, (186, 198, 212, 255))],
    )
    s_knob_side_gold = b.linear_gradient(
        26.0,
        30.0,
        42.0,
        36.0,
        [(0.0, (184, 198, 214, 255)), (1.0, (92, 108, 126, 255))],
    )
    s_knob_top_2 = b.radial_gradient(
        31.5,
        27.5,
        9.0,
        6.0,
        [(0.0, (255, 255, 255, 255)), (0.65, (238, 244, 250, 255)), (1.0, (186, 198, 212, 255))],
    )
    s_knob_shadow = b.solid(0, 0, 0, 75)
    s_knob_dot_blue = b.solid(44, 126, 232)
    s_knob_dot_gold = b.solid(238, 154, 0)

    # Isometric deck geometry (diamond rotated ~26 deg like Haiku Prefs/Hardware icons)
    # Top diamond vertices: Back(31, 8), Right(59, 22), Front(33, 44), Left(5, 30)
    # Extrusion height: +11px downwards
    p_shadow = b.ellipse(33.5, 45.0, 29.0, 15.5)
    p_top = b.polygon([(31.0, 8.0), (59.0, 22.0), (33.0, 44.0), (5.0, 30.0)])
    p_left = b.polygon([(5.0, 30.0), (33.0, 44.0), (33.0, 55.0), (5.0, 41.0)])
    p_right = b.polygon([(33.0, 44.0), (59.0, 22.0), (59.0, 33.0), (33.0, 55.0)])
    p_silhouette = b.polygon(
        [(31.0, 8.0), (59.0, 22.0), (59.0, 33.0), (33.0, 55.0), (5.0, 41.0), (5.0, 30.0)]
    )
    p_front_ridge = b.polygon([(6.5, 30.2), (33.0, 43.2), (57.5, 22.4)], closed=False)

    # Slider tracks aligned cleanly along the deck's (Left->Back / Front->Right) axis
    # Direction vector along deck width: u = (+26, -22) normalized ~= (+0.763, -0.646)
    # Top slider groove (upper-left to upper-right):
    p_groove1 = b.polygon([(12.5, 29.0), (41.0, 13.5), (45.2, 16.0), (16.7, 31.5)])
    p_fill1 = b.polygon([(13.5, 28.8), (38.8, 15.0), (42.0, 16.9), (16.7, 30.7)])

    # Bottom slider groove (parallel, shifted toward front-right):
    p_groove2 = b.polygon([(22.5, 35.2), (50.5, 20.0), (54.7, 22.5), (26.7, 37.7)])
    p_fill2 = b.polygon([(23.5, 35.0), (37.5, 27.4), (40.7, 29.3), (26.7, 36.9)])

    # Knob 1 (top blue slider, positioned upper-right at cx=40, cy=15.5)
    p_k1_sh = b.ellipse(41.2, 20.5, 7.6, 4.9)
    p_k1_body = b.polygon(
        [(33.0, 14.5), (47.0, 14.5), (47.0, 19.2), (40.0, 22.8), (33.0, 19.2)]
    )
    p_k1_bot = b.ellipse(40.0, 19.2, 7.0, 4.4)
    p_k1_top = b.ellipse(40.0, 14.5, 7.0, 4.4)
    p_k1_dot = b.ellipse(40.0, 14.5, 2.9, 1.8)

    # Knob 2 (bottom gold slider, positioned center-left at cx=33.5, cy=29.5)
    p_k2_sh = b.ellipse(34.7, 34.5, 7.6, 4.9)
    p_k2_body = b.polygon(
        [(26.5, 28.5), (40.5, 28.5), (40.5, 33.2), (33.5, 36.8), (26.5, 33.2)]
    )
    p_k2_bot = b.ellipse(33.5, 33.2, 7.0, 4.4)
    p_k2_top = b.ellipse(33.5, 28.5, 7.0, 4.4)
    p_k2_dot = b.ellipse(33.5, 28.5, 2.9, 1.8)

    # Render layers (back to front)
    b.fill(s_shadow, [p_shadow])
    b.fill(s_left_wall, [p_left])
    b.fill(s_right_wall, [p_right])
    b.fill(s_top_deck, [p_top])
    b.stroke(s_deck_hilite, [p_front_ridge], width=1.6)
    b.stroke(s_outline, [p_silhouette], width=2.8)
    b.stroke(s_outline, [b.polygon([(33.0, 44.0), (33.0, 55.0)], closed=False)], width=1.6)

    # Slider channels + glowing BeOS fills
    b.fill(s_groove, [p_groove1])
    b.stroke(s_outline, [p_groove1], width=1.4)
    b.fill(s_blue_bar, [p_fill1])

    b.fill(s_groove, [p_groove2])
    b.stroke(s_outline, [p_groove2], width=1.4)
    b.fill(s_gold_bar, [p_fill2])

    # Sculpted 3D Knob 1 (blue)
    b.fill(s_knob_shadow, [p_k1_sh])
    b.fill(s_knob_side_blue, [p_k1_bot, p_k1_body])
    b.stroke(s_outline, [p_k1_bot], width=2.4)
    b.fill(s_knob_top, [p_k1_top])
    b.stroke(s_outline, [p_k1_top], width=2.0)
    b.fill(s_knob_dot_blue, [p_k1_dot])

    # Sculpted 3D Knob 2 (gold)
    b.fill(s_knob_shadow, [p_k2_sh])
    b.fill(s_knob_side_gold, [p_k2_bot, p_k2_body])
    b.stroke(s_outline, [p_k2_bot], width=2.4)
    b.fill(s_knob_top_2, [p_k2_top])
    b.stroke(s_outline, [p_k2_top], width=2.0)
    b.fill(s_knob_dot_gold, [p_k2_dot])

    return b.build()


def build_notification_center_icon() -> bytes:
    """
    Authentic BeOS/Haiku 3D sculpted glossy Golden Bell icon:
    - Soft translucent ground drop shadow
    - Dark bronze bell interior cavity + gleaming 3D spherical brass clapper
    - Sculpted flared metallic BeOS gold/amber dome with warm gradient
    - Luminous white curved specular sheen on upper-left cheek
    - Golden top crown ring finial and bold warm dark BeOS outline
    """
    b = HvifBuilder()

    s_shadow = b.radial_gradient(
        33.0,
        56.5,
        24.0,
        7.5,
        [(0.0, (0, 0, 0, 130)), (0.68, (0, 0, 0, 56)), (1.0, (0, 0, 0, 0))],
    )
    s_outline = b.solid(38, 22, 4)
    s_finial = b.linear_gradient(
        26.0,
        4.0,
        38.0,
        15.0,
        [(0.0, (255, 245, 168, 255)), (0.55, (255, 196, 16, 255)), (1.0, (176, 94, 0, 255))],
    )
    s_mouth_dark = b.linear_gradient(
        18.0,
        44.0,
        46.0,
        52.0,
        [(0.0, (118, 58, 4, 255)), (0.5, (58, 26, 2, 255)), (1.0, (96, 44, 4, 255))],
    )
    s_clapper = b.radial_gradient(
        30.0,
        51.0,
        7.5,
        7.5,
        [
            (0.0, (255, 250, 200, 255)),
            (0.45, (255, 196, 24, 255)),
            (1.0, (148, 72, 0, 255)),
        ],
    )
    s_bell_gold = b.linear_gradient(
        14.0,
        14.0,
        52.0,
        48.0,
        [
            (0.0, (255, 248, 190, 255)),
            (0.26, (255, 214, 42, 255)),
            (0.62, (244, 158, 0, 255)),
            (1.0, (176, 84, 0, 255)),
        ],
    )
    s_rim_gold = b.linear_gradient(
        12.0,
        44.0,
        52.0,
        50.0,
        [
            (0.0, (255, 238, 140, 255)),
            (0.45, (255, 194, 16, 255)),
            (1.0, (182, 92, 0, 255)),
        ],
    )
    s_gloss = b.linear_gradient(
        21.0,
        16.0,
        30.0,
        38.0,
        [(0.0, (255, 255, 255, 220)), (1.0, (255, 255, 255, 25))],
    )
    s_rim_shine = b.solid(255, 252, 224, 190)

    # Paths
    p_shadow = b.ellipse(33.0, 56.5, 23.0, 6.8)
    p_finial = b.ellipse(32.0, 9.5, 5.2, 5.0)
    p_clapper = b.ellipse(32.0, 52.5, 6.8, 6.2)
    p_mouth = b.ellipse(32.0, 48.0, 21.5, 6.0)

    # Contoured 3D BeOS bell body (smooth cubic Bezier silhouette)
    # Top crown -> right flank -> flared skirt -> curved 3D front bottom lip -> left flank
    p_bell = b.bezier(
        [
            # Crown top center
            (32.0, 12.0, 22.0, 12.0, 42.0, 12.0),
            # Right shoulder curving into bell body
            (47.0, 26.5, 47.0, 17.0, 47.0, 35.0),
            # Right flared skirt outer edge
            (55.5, 45.5, 51.0, 40.5, 56.5, 48.5),
            # Front bottom rim curve (gently convex for 3D perspective!)
            (32.0, 51.5, 46.0, 51.5, 18.0, 51.5),
            # Left flared skirt outer edge
            (8.5, 45.5, 7.5, 48.5, 13.0, 40.5),
            # Left shoulder curving back up to crown
            (17.0, 26.5, 17.0, 35.0, 17.0, 17.0),
        ],
        closed=True,
    )

    # Subtle 3D rim band along the bottom skirt
    p_rim_band = b.bezier(
        [
            (10.0, 44.5, 10.0, 44.5, 19.0, 48.0),
            (32.0, 48.5, 24.0, 48.5, 40.0, 48.5),
            (54.0, 44.5, 45.0, 48.0, 54.0, 44.5),
            (54.5, 46.8, 54.5, 46.8, 45.5, 51.0),
            (32.0, 51.5, 40.5, 51.5, 23.5, 51.5),
            (9.5, 46.8, 18.5, 51.0, 9.5, 46.8),
        ],
        closed=True,
    )

    # Glossy white curved highlight on upper-left cheek of the bell
    p_gloss = b.bezier(
        [
            (28.5, 15.5, 26.0, 15.5, 29.8, 16.5),
            (24.0, 25.5, 25.8, 19.8, 22.6, 30.8),
            (19.5, 39.2, 20.6, 35.8, 17.0, 39.6),
            (17.2, 36.2, 16.5, 38.4, 18.4, 31.0),
            (21.2, 21.5, 19.4, 26.2, 23.6, 16.8),
        ],
        closed=True,
    )

    p_rim_highlight = b.bezier(
        [
            (13.5, 46.0, 13.5, 46.0, 21.0, 49.0),
            (32.0, 49.3, 26.0, 49.3, 38.0, 49.3),
        ],
        closed=False,
    )

    # Layer composition (back to front)
    b.fill(s_shadow, [p_shadow])
    b.fill(s_finial, [p_finial])
    b.stroke(s_outline, [p_finial], width=2.8)
    b.fill(s_mouth_dark, [p_mouth])
    b.stroke(s_outline, [p_mouth], width=2.4)
    b.fill(s_clapper, [p_clapper])
    b.stroke(s_outline, [p_clapper], width=2.6)
    b.fill(s_bell_gold, [p_bell])
    b.fill(s_rim_gold, [p_rim_band])
    b.fill(s_gloss, [p_gloss])
    b.stroke(s_rim_shine, [p_rim_highlight], width=1.6)
    b.stroke(s_outline, [p_bell], width=3.0)

    return b.build()


def build_privacy_icon() -> bytes:
    """
    Authentic BeOS/Haiku 3D Privacy Shield & Padlock icon:
    - Soft translucent ground shadow
    - Sculpted beveled silver outer shield rim
    - Glossy BeOS Cobalt Blue inner shield face with curved top-left highlight
    - Gleaming BeOS Golden Padlock with brushed steel shackle & dark keyhole
    - Crisp dark BeOS contour outline
    """
    b = HvifBuilder()

    s_shadow = b.radial_gradient(
        32.0,
        57.5,
        21.0,
        5.5,
        [(0.0, (0, 0, 0, 120)), (0.72, (0, 0, 0, 48)), (1.0, (0, 0, 0, 0))],
    )
    s_outline = b.solid(24, 30, 38)
    s_rim = b.linear_gradient(
        10.0,
        6.0,
        54.0,
        56.0,
        [
            (0.0, (250, 252, 255, 255)),
            (0.50, (206, 216, 228, 255)),
            (1.0, (124, 140, 158, 255)),
        ],
    )
    s_shield = b.linear_gradient(
        14.0,
        10.0,
        50.0,
        54.0,
        [
            (0.0, (92, 162, 232, 255)),
            (0.45, (44, 108, 182, 255)),
            (1.0, (24, 62, 118, 255)),
        ],
    )
    s_gloss = b.linear_gradient(
        14.0,
        10.0,
        36.0,
        34.0,
        [(0.0, (255, 255, 255, 130)), (1.0, (255, 255, 255, 0))],
    )
    s_shackle = b.linear_gradient(
        24.0,
        18.0,
        40.0,
        32.0,
        [
            (0.0, (245, 248, 252, 255)),
            (0.55, (186, 198, 212, 255)),
            (1.0, (120, 134, 150, 255)),
        ],
    )
    s_lock_gold = b.linear_gradient(
        22.0,
        29.0,
        42.0,
        46.0,
        [
            (0.0, (255, 232, 112, 255)),
            (0.50, (255, 196, 18, 255)),
            (1.0, (208, 126, 0, 255)),
        ],
    )
    s_keyhole = b.solid(42, 32, 16)

    p_shadow = b.ellipse(32.0, 57.5, 20.0, 4.8)

    p_outer_shield = b.bezier(
        [
            (32.0, 6.0, 25.0, 8.0, 39.0, 8.0),
            (53.0, 13.0, 48.0, 11.2, 53.0, 18.0),
            (51.0, 34.0, 53.0, 24.0, 48.0, 43.0),
            (32.0, 57.0, 40.5, 52.5, 23.5, 52.5),
            (13.0, 34.0, 16.0, 43.0, 11.0, 24.0),
            (11.0, 13.0, 11.0, 18.0, 16.0, 11.2),
        ],
        closed=True,
    )

    p_inner_shield = b.bezier(
        [
            (32.0, 10.2, 26.5, 11.8, 37.5, 11.8),
            (49.0, 16.0, 45.0, 14.5, 49.0, 20.0),
            (47.2, 33.4, 49.0, 25.0, 44.8, 40.8),
            (32.0, 52.2, 39.0, 48.4, 25.0, 48.4),
            (16.8, 33.4, 19.2, 40.8, 15.0, 25.0),
            (15.0, 16.0, 15.0, 20.0, 19.0, 14.5),
        ],
        closed=True,
    )

    p_gloss = b.bezier(
        [
            (32.0, 11.0, 27.0, 12.2, 36.5, 12.0),
            (47.2, 16.4, 43.8, 15.0, 46.8, 20.0),
            (32.0, 27.0, 41.0, 23.0, 22.0, 31.0),
            (16.4, 28.0, 18.0, 29.8, 15.8, 22.0),
            (15.8, 16.4, 15.8, 19.8, 19.6, 15.0),
        ],
        closed=True,
    )

    p_shackle = b.bezier(
        [
            (25.5, 31.0, 25.5, 31.0, 25.5, 25.0),
            (32.0, 18.5, 25.5, 18.5, 38.5, 18.5),
            (38.5, 31.0, 38.5, 25.0, 38.5, 31.0),
        ],
        closed=False,
    )

    p_lock_body = b.polygon(
        [(22.0, 29.5), (42.0, 29.5), (42.0, 44.5), (22.0, 44.5)],
        closed=True,
    )
    p_key_circle = b.ellipse(32.0, 35.5, 2.6, 2.6)
    p_key_slot = b.polygon(
        [(30.7, 36.5), (33.3, 36.5), (33.8, 41.2), (30.2, 41.2)],
        closed=True,
    )

    b.fill(s_shadow, [p_shadow])
    b.fill(s_rim, [p_outer_shield])
    b.fill(s_shield, [p_inner_shield])
    b.fill(s_gloss, [p_gloss])
    b.stroke(s_outline, [p_outer_shield], width=2.8)
    b.stroke(s_outline, [p_shackle], width=5.6)
    b.stroke(s_shackle, [p_shackle], width=2.8)
    b.fill(s_lock_gold, [p_lock_body])
    b.stroke(s_outline, [p_lock_body], width=2.2)
    b.fill(s_keyhole, [p_key_circle, p_key_slot])

    return b.build()


def format_rdef_hex(hvif: bytes) -> str:
    lines = []
    hx = hvif.hex().upper()
    for i in range(0, len(hx), 64):
        lines.append(f'\t$"{hx[i:i + 64]}"')
    return "resource vector_icon {\n" + "\n".join(lines) + "\n};"


def update_rdef(path: pathlib.Path, hvif: bytes) -> None:
    text = path.read_text(encoding="utf-8")
    new_block = format_rdef_hex(hvif)
    updated, n = re.subn(
        r"resource vector_icon \{[^}]*\};",
        new_block,
        text,
        count=1,
        flags=re.S,
    )
    if n != 1:
        raise RuntimeError(f"Could not find resource vector_icon block in {path}")
    path.write_text(updated, encoding="utf-8")


def write_tray_header(cc_hvif: bytes, nc_hvif: bytes) -> None:
    def fmt_array(name: str, data: bytes) -> str:
        rows = []
        for i in range(0, len(data), 12):
            chunk = ", ".join(f"0x{b:02X}" for b in data[i : i + 12])
            rows.append(f"\t{chunk},")
        body = "\n".join(rows)
        return (
            f"static const uint8 {name}[] = {{\n{body}\n}};\n"
            f"static const size_t {name}Size = sizeof({name});\n"
        )

    header = (
        "/*\n"
        " * Copyright 2026, RenkuOS Contributors.\n"
        " * SPDX-License-Identifier: MIT\n"
        " *\n"
        " * Auto-generated by scripts/generate-icons.py — native BeOS/Haiku\n"
        " * HVIF vector icons for RenkuControlCenter & RenkuNotificationCenter.\n"
        " */\n\n"
        "#ifndef RENKU_SHELL_ICONS_H\n"
        "#define RENKU_SHELL_ICONS_H\n\n"
        "#include <SupportDefs.h>\n"
        "#include <stddef.h>\n\n"
        + fmt_array("kControlCenterHvif", cc_hvif)
        + "\n"
        + fmt_array("kNotificationCenterHvif", nc_hvif)
        + "\n#endif // RENKU_SHELL_ICONS_H\n"
    )
    (ROOT / "tray" / "RenkuShellIcons.h").write_text(header, encoding="utf-8")


def main() -> int:
    cc = build_control_center_icon()
    nc = build_notification_center_icon()
    pv = build_privacy_icon()

    update_rdef(ROOT / "packaging" / "RenkuControlCenter.rdef", cc)
    update_rdef(ROOT / "packaging" / "RenkuNotificationCenter.rdef", nc)
    update_rdef(ROOT / "packaging" / "RenkuPrivacy.rdef", pv)
    update_rdef(ROOT / "packaging" / "RenkuShellTray.rdef", cc)
    write_tray_header(cc, nc)

    print(f"Control Center HVIF: {len(cc)} bytes")
    print(f"Notification Center HVIF: {len(nc)} bytes")
    print(f"Privacy HVIF: {len(pv)} bytes")

    if "--dump-dir" in sys.argv:
        idx = sys.argv.index("--dump-dir")
        out_dir = pathlib.Path(sys.argv[idx + 1])
        out_dir.mkdir(parents=True, exist_ok=True)
        (out_dir / "control_center.hvif").write_bytes(cc)
        (out_dir / "notification_center.hvif").write_bytes(nc)
        (out_dir / "privacy.hvif").write_bytes(pv)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
