#!/usr/bin/env python3
# Copyright 2026, RenkuOS Contributors.
# SPDX-License-Identifier: MIT
#
# Generates original MIT-licensed Haiku HVIF vector icons (.rdef) for:
# - RenkuControlCenter (/boot/system/apps/RenkuControlCenter)
# - RenkuNotificationCenter (/boot/system/apps/RenkuNotificationCenter)
# - RenkuShellTray (/boot/system/add-ons/RenkuShell/RenkuShellTray)

import math
import os


def write_coord(val: float) -> bytes:
    val = max(-128.0, min(192.0, val))
    if abs(val - round(val)) < 1e-4 and -32.0 <= val <= 95.0:
        return bytes([int(round(val)) + 32])
    raw = int(round((val + 128.0) * 102.0)) | 0x8000
    return bytes([(raw >> 8) & 0xFF, raw & 0xFF])


def circle_points(cx: float, cy: float, r: float, segments: int = 24):
    return [
        (
            cx + r * math.cos(2 * math.pi * i / segments),
            cy + r * math.sin(2 * math.pi * i / segments),
        )
        for i in range(segments)
    ]


def rounded_rect_points(x0: float, y0: float, x1: float, y1: float, r: float, segs: int = 5):
    pts = []
    corners = [
        (x1 - r, y0 + r, -math.pi / 2, 0.0),
        (x1 - r, y1 - r, 0.0, math.pi / 2),
        (x0 + r, y1 - r, math.pi / 2, math.pi),
        (x0 + r, y0 + r, math.pi, 3 * math.pi / 2),
    ]
    for cx, cy, a0, a1 in corners:
        for i in range(segs + 1):
            a = a0 + (a1 - a0) * (i / segs)
            pts.append((cx + r * math.cos(a), cy + r * math.sin(a)))
    return pts


def build_hvif(styles, paths, shapes) -> bytes:
    out = bytearray(b"ncif")
    out.append(len(styles))
    for r, g, b in styles:
        out.extend([3, r, g, b])
    out.append(len(paths))
    for pts in paths:
        out.append(0x0A)
        out.append(len(pts))
        for x, y in pts:
            out.extend(write_coord(x))
            out.extend(write_coord(y))
    out.append(len(shapes))
    for style_idx, path_idx in shapes:
        out.extend([10, style_idx, 1, path_idx, 0])
    return bytes(out)


def control_center_hvif() -> bytes:
    styles = [
        (0x1F, 0x42, 0x66),  # 0: dark steel edge
        (0x33, 0x66, 0x98),  # 1: RenkuOS steel blue plate
        (0x48, 0x7E, 0xB2),  # 2: top sheen
        (0xFF, 0xFF, 0xFF),  # 3: white capsule
        (0xFF, 0xCB, 0x00),  # 4: golden knob
        (0x9E, 0x7B, 0x12),  # 5: ochre knob border
        (0xD6, 0xEC, 0xFF),  # 6: soft sky track
    ]
    paths = [
        rounded_rect_points(4, 4, 60, 60, 12, 5),         # 0 outer
        rounded_rect_points(6.5, 6.5, 57.5, 57.5, 10, 5), # 1 inner
        rounded_rect_points(8, 8, 56, 30, 8, 4),          # 2 sheen
        rounded_rect_points(14, 18, 50, 29, 5.5, 4),      # 3 top pill
        rounded_rect_points(14, 35, 50, 46, 5.5, 4),      # 4 bottom pill
        circle_points(24, 23.5, 5.8, 16),                 # 5 top knob ring
        circle_points(24, 23.5, 4.4, 16),                 # 6 top knob fill
        circle_points(40, 40.5, 5.8, 16),                 # 7 bottom knob ring
        circle_points(40, 40.5, 4.4, 16),                 # 8 bottom knob fill
    ]
    shapes = [
        (0, 0),
        (1, 1),
        (2, 2),
        (6, 3),
        (3, 4),
        (5, 5),
        (4, 6),
        (0, 7),
        (1, 8),
    ]
    return build_hvif(styles, paths, shapes)


def notification_center_hvif() -> bytes:
    styles = [
        (0x1F, 0x42, 0x66),  # 0: dark steel edge
        (0x33, 0x66, 0x98),  # 1: RenkuOS steel blue plate
        (0x48, 0x7E, 0xB2),  # 2: top sheen
        (0xFF, 0xFF, 0xFF),  # 3: white bell
        (0xFF, 0xCB, 0x00),  # 4: golden unread badge
        (0x9E, 0x7B, 0x12),  # 5: ochre badge ring
    ]
    # Stylized bell silhouette
    bell = [
        (32, 14), (39, 16), (43, 22), (44, 35), (49, 42),
        (49, 45), (15, 45), (15, 42), (20, 35), (21, 22), (25, 16),
    ]
    paths = [
        rounded_rect_points(4, 4, 60, 60, 12, 5),         # 0 outer
        rounded_rect_points(6.5, 6.5, 57.5, 57.5, 10, 5), # 1 inner
        rounded_rect_points(8, 8, 56, 30, 8, 4),          # 2 sheen
        bell,                                             # 3 bell body
        circle_points(32, 49, 4.2, 16),                   # 4 clapper
        circle_points(46, 18, 7.6, 18),                   # 5 badge border
        circle_points(46, 18, 6.0, 18),                   # 6 badge fill
    ]
    shapes = [
        (0, 0),
        (1, 1),
        (2, 2),
        (3, 3),
        (3, 4),
        (5, 5),
        (4, 6),
    ]
    return build_hvif(styles, paths, shapes)


def format_rdef_bytes(data: bytes) -> str:
    hex_str = data.hex().upper()
    lines = []
    for i in range(0, len(hex_str), 64):
        lines.append(f'\t$"{hex_str[i:i+64]}"')
    return "\n".join(lines)


def write_rdef(path: str, sig: str, flags: str, short_info: str, long_info: str, hvif: bytes | None):
    body = [
        f'resource app_signature "{sig}";',
        "",
        f"resource app_flags {flags};",
        "",
        "resource app_version {",
        "\tmajor      = 0,",
        "\tmiddle     = 1,",
        "\tminor      = 0,",
        "\tvariety    = B_APPV_FINAL,",
        "\tinternal   = 0,",
        f'\tshort_info = "{short_info}",',
        f'\tlong_info  = "{long_info}"',
        "};",
    ]
    if hvif is not None:
        body.extend([
            "",
            "resource vector_icon {",
            format_rdef_bytes(hvif),
            "};",
        ])
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(body) + "\n")


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    pkg_dir = os.path.join(root, "packaging")
    os.makedirs(pkg_dir, exist_ok=True)

    write_rdef(
        os.path.join(pkg_dir, "RenkuControlCenter.rdef"),
        "application/x-vnd.RenkuOS-ControlCenter",
        "B_MULTIPLE_LAUNCH | B_BACKGROUND_APP",
        "Control Center",
        "Control Center 0.1.0 - Quick system toggles and sliders for RenkuOS",
        control_center_hvif(),
    )
    write_rdef(
        os.path.join(pkg_dir, "RenkuNotificationCenter.rdef"),
        "application/x-vnd.RenkuOS-NotificationCenter",
        "B_MULTIPLE_LAUNCH | B_BACKGROUND_APP",
        "Notification Center",
        "Notification Center 0.1.0 - Persistent notification history for RenkuOS",
        notification_center_hvif(),
    )
    write_rdef(
        os.path.join(pkg_dir, "RenkuShellTray.rdef"),
        "application/x-vnd.RenkuOS-ShellTray",
        "B_MULTIPLE_LAUNCH | B_BACKGROUND_APP",
        "RenkuShell Tray",
        "RenkuShell Tray 0.1.0 - Deskbar replicant for Control & Notification Center",
        control_center_hvif(),
    )
    print("Generated .rdef files cleanly.")


if __name__ == "__main__":
    main()
