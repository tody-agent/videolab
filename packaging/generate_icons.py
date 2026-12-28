from __future__ import annotations

import io
import struct
from pathlib import Path

from PIL import Image, ImageDraw

ROOT_DIR = Path(__file__).resolve().parent.parent
ASSETS_DIR = ROOT_DIR / "packaging" / "assets"


def render_app_icon(size: int = 1024) -> Image.Image:
    """Render an Apple HIG Cupertino-style blue squircle icon with a crisp play glyph."""
    img = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    draw = ImageDraw.Draw(img)

    pad = int(size * 0.08)
    radius = int(size * 0.225)

    # Subtle layered Cupertino blue vertical gradient inside rounded squircle mask
    grad = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    gdraw = ImageDraw.Draw(grad)
    top_rgb = (10, 132, 255)      # Apple systemBlue dark-vibrant
    bot_rgb = (0, 102, 214)       # Deep Cupertino blue
    for y in range(pad, size - pad):
        t = (y - pad) / max(1, (size - 2 * pad - 1))
        r = int(top_rgb[0] * (1 - t) + bot_rgb[0] * t)
        g = int(top_rgb[1] * (1 - t) + bot_rgb[1] * t)
        b = int(top_rgb[2] * (1 - t) + bot_rgb[2] * t)
        gdraw.line([(pad, y), (size - pad, y)], fill=(r, g, b, 255))

    mask = Image.new("L", (size, size), 0)
    mdraw = ImageDraw.Draw(mask)
    mdraw.rounded_rectangle(
        (pad, pad, size - pad, size - pad),
        radius=radius,
        fill=255,
    )
    img.paste(grad, (0, 0), mask)

    # Soft top specular hairline
    draw.rounded_rectangle(
        (pad + 3, pad + 3, size - pad - 3, size - pad - 3),
        radius=max(1, radius - 3),
        outline=(255, 255, 255, 58),
        width=max(2, size // 180),
    )

    # Crisp white rounded play triangle + subtle film-frame accent bars
    cx, cy = size * 0.52, size * 0.50
    tri_r = size * 0.22
    pts = [
        (cx - tri_r * 0.78, cy - tri_r * 0.92),
        (cx - tri_r * 0.78, cy + tri_r * 0.92),
        (cx + tri_r * 1.05, cy),
    ]
    draw.polygon(pts, fill=(255, 255, 255, 250))

    # Subtle rounded film strip ticks on left edge inside squircle
    tick_x = int(size * 0.215)
    tick_w = int(size * 0.045)
    tick_h = int(size * 0.095)
    for offset in (-0.20, 0.0, 0.20):
        ty = int(size * (0.50 + offset) - tick_h / 2)
        draw.rounded_rectangle(
            (tick_x, ty, tick_x + tick_w, ty + tick_h),
            radius=max(2, tick_w // 3),
            fill=(255, 255, 255, 195),
        )

    return img


def write_icns(base_img: Image.Image, out_path: Path) -> None:
    """Write a native macOS .icns file using standard PNG-encoded ICNS icon types."""
    # Standard macOS PNG icon chunks supported natively from macOS 10.7 through macOS 26
    chunks_spec = [
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ]
    body = bytearray()
    for icon_type, dim in chunks_spec:
        resized = base_img.resize((dim, dim), Image.Resampling.LANCZOS)
        buf = io.BytesIO()
        resized.save(buf, format="PNG")
        png_bytes = buf.getvalue()
        body.extend(icon_type)
        body.extend(struct.pack(">I", 8 + len(png_bytes)))
        body.extend(png_bytes)

    total_len = 8 + len(body)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    with out_path.open("wb") as f:
        f.write(b"icns")
        f.write(struct.pack(">I", total_len))
        f.write(body)


def generate_all_icons(assets_dir: Path = ASSETS_DIR) -> dict[str, Path]:
    assets_dir.mkdir(parents=True, exist_ok=True)
    base_img = render_app_icon(1024)

    png_path = assets_dir / "icon.png"
    ico_path = assets_dir / "icon.ico"
    icns_path = assets_dir / "icon.icns"

    base_img.save(png_path, format="PNG")
    base_img.save(
        ico_path,
        format="ICO",
        sizes=[(16, 16), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)],
    )
    write_icns(base_img, icns_path)
    return {"png": png_path, "ico": ico_path, "icns": icns_path}


if __name__ == "__main__":
    generated = generate_all_icons()
    for kind, path in generated.items():
        print(f"Generated {kind}: {path} ({path.stat().st_size} bytes)")
