from __future__ import annotations

import asyncio
import hashlib
import importlib.util
import inspect
import json
import re
import shutil
import subprocess
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFilter, ImageFont, ImageOps

MAX_NANO3_REFS = 14
OMNI_MIN_DURATION = 3
OMNI_MAX_DURATION = 15
SUPPORTED_VIDEO_MODELS = frozenset({"omni-1.2", "veo-lite"})

_UUID_RE = re.compile(
    r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$"
)
_SHOT_INDEX_RE = re.compile(r"(\d+)")

_AUTH_ERROR_PATTERNS = (
    "not signed in",
    "signed out",
    "sign in",
    "log in",
    "login required",
    "auth required",
    "not authenticated",
    "authentication failed",
    "authentication required",
    "session expired",
    "unauthorized",
    "unauthenticated",
    "accounts.google.com",
    "re-authenticate",
    "reauth",
    "not eligible",
)

_ASPECT_SIZES: dict[str, tuple[int, int]] = {
    "9:16": (1080, 1920),
    "1:1": (1080, 1080),
    "16:9": (1920, 1080),
    "4:5": (1080, 1350),
}

_DEMO_THEMES: tuple[dict[str, Any], ...] = (
    {
        "name": "Morning Vanity",
        "top_rgb": (250, 246, 241),
        "bottom_rgb": (236, 226, 212),
        "surface_rgb": (244, 240, 234),
        "surface_line": (222, 213, 200),
        "accent_rgb": (176, 128, 76),
        "pill_bg": (255, 255, 255, 215),
        "pill_fg": (56, 46, 38),
        "style": "vanity",
    },
    {
        "name": "Japandi Tile",
        "top_rgb": (241, 245, 242),
        "bottom_rgb": (222, 231, 225),
        "surface_rgb": (228, 215, 196),
        "surface_line": (205, 190, 170),
        "accent_rgb": (74, 107, 94),
        "pill_bg": (255, 255, 255, 215),
        "pill_fg": (38, 52, 46),
        "style": "tile",
    },
    {
        "name": "Travertine Stone",
        "top_rgb": (247, 242, 234),
        "bottom_rgb": (228, 214, 196),
        "surface_rgb": (233, 222, 206),
        "surface_line": (208, 194, 174),
        "accent_rgb": (146, 114, 82),
        "pill_bg": (255, 252, 247, 220),
        "pill_fg": (58, 48, 38),
        "style": "stone",
    },
    {
        "name": "Minimalist Desk",
        "top_rgb": (245, 247, 250),
        "bottom_rgb": (226, 233, 242),
        "surface_rgb": (249, 250, 252),
        "surface_line": (212, 220, 230),
        "accent_rgb": (64, 92, 132),
        "pill_bg": (255, 255, 255, 220),
        "pill_fg": (36, 46, 62),
        "style": "desk",
    },
)

_FONT_BOLD_CANDIDATES = (
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf",
)
_FONT_REGULAR_CANDIDATES = (
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/freefont/FreeSans.ttf",
)


class GflowError(RuntimeError):
    """Error raised when invoking the gflow CLI or validating its outputs."""

    def __init__(
        self,
        message: str,
        *,
        signed_out: bool = False,
        exit_code: int = 1,
    ) -> None:
        super().__init__(message)
        self.signed_out = signed_out
        self.exit_code = exit_code


def _is_auth_error(text: str) -> bool:
    lowered = text.lower()
    return any(pattern in lowered for pattern in _AUTH_ERROR_PATTERNS)


def _validate_local_ref_path(raw_ref: Path | str, *, label: str = "--ref") -> Path:
    raw_text = str(raw_ref).strip()
    if not raw_text:
        raise ValueError(f"{label} path must not be empty")
    if raw_text.startswith("@"):
        raise ValueError(
            f"{label} must be a local file path, not an @Name reference: {raw_text}"
        )
    if _UUID_RE.fullmatch(raw_text):
        raise ValueError(
            f"{label} must be a local file path, not a UUID reference: {raw_text}"
        )
    path = Path(raw_text).expanduser()
    if not path.exists() or not path.is_file():
        raise ValueError(f"{label} file does not exist: {path}")
    return path.resolve()


def build_image_i2i_cmd(
    prompt: str,
    refs: list[Path],
    out_file: Path,
    project_id: str,
    profile: str = "default",
    model: str = "nano3",
    aspect: str = "9:16",
    gflow_bin: str = "gflow",
) -> list[str]:
    """Build and validate a `gflow image i2i` command using local --ref paths only."""
    if not prompt or not prompt.strip():
        raise ValueError("prompt must not be empty")
    if not project_id or not project_id.strip():
        raise ValueError("project_id must not be empty")
    if not profile or not profile.strip():
        raise ValueError("profile must not be empty")
    if not refs:
        raise ValueError("At least one local --ref image is required")
    if model == "nano3" and len(refs) > MAX_NANO3_REFS:
        raise ValueError(
            f"Model nano3 supports at most {MAX_NANO3_REFS} --ref files, got {len(refs)}"
        )

    resolved_refs = [_validate_local_ref_path(ref, label="--ref") for ref in refs]
    cmd = [
        gflow_bin,
        "image",
        "i2i",
        prompt,
        "--model",
        model,
        "--aspect",
        aspect,
    ]
    for resolved_ref in resolved_refs:
        cmd.extend(["--ref", str(resolved_ref)])
    cmd.extend(
        [
            "--out-file",
            str(Path(out_file).resolve()),
            "--project",
            project_id.strip(),
            "--profile",
            profile.strip(),
        ]
    )
    return cmd


def build_video_i2v_cmd(
    initial_frame: Path,
    prompt: str,
    out_file: Path,
    project_id: str,
    profile: str = "default",
    model: str = "omni-1.2",
    duration_sec: int | float | None = None,
    aspect: str = "9:16",
    gflow_bin: str = "gflow",
) -> list[str]:
    """Build and validate a `gflow video i2v` command respecting model flag rules."""
    if not prompt or not prompt.strip():
        raise ValueError("prompt must not be empty")
    if not project_id or not project_id.strip():
        raise ValueError("project_id must not be empty")
    if not profile or not profile.strip():
        raise ValueError("profile must not be empty")
    if model not in SUPPORTED_VIDEO_MODELS:
        raise ValueError(
            f"Unsupported video model '{model}'. Expected one of {sorted(SUPPORTED_VIDEO_MODELS)}"
        )

    frame_path = _validate_local_ref_path(initial_frame, label="--initial-frame")

    cmd = [
        gflow_bin,
        "video",
        "i2v",
        "--initial-frame",
        str(frame_path),
        prompt,
        "--model",
        model,
        "--aspect",
        aspect,
    ]

    # veo-lite must omit --duration, --resolution, and --end-frame.
    if model == "omni-1.2":
        if duration_sec is None:
            duration_int = 4
        elif isinstance(duration_sec, bool):
            raise ValueError("duration_sec must be numeric, not bool")
        else:
            duration_int = int(round(duration_sec))
        if not (OMNI_MIN_DURATION <= duration_int <= OMNI_MAX_DURATION):
            raise ValueError(
                f"omni-1.2 duration_sec must be between {OMNI_MIN_DURATION} and "
                f"{OMNI_MAX_DURATION}, got {duration_sec}"
            )
        cmd.extend(["--duration", str(duration_int)])

    cmd.extend(
        [
            "--project",
            project_id.strip(),
            "--out-file",
            str(Path(out_file).resolve()),
            "--profile",
            profile.strip(),
        ]
    )
    return cmd


def _load_font(size: int, *, bold: bool = False) -> ImageFont.FreeTypeFont | ImageFont.ImageFont:
    candidates = _FONT_BOLD_CANDIDATES if bold else _FONT_REGULAR_CANDIDATES
    for font_path in candidates:
        if Path(font_path).is_file():
            try:
                return ImageFont.truetype(font_path, size=size)
            except OSError:
                continue
    return ImageFont.load_default()


def _select_demo_theme(
    shot_label: str, prompt: str, theme_index: int | None
) -> dict[str, Any]:
    if theme_index is not None:
        return _DEMO_THEMES[theme_index % len(_DEMO_THEMES)]
    match = _SHOT_INDEX_RE.search(shot_label or "")
    if match:
        idx = max(0, int(match.group(1)) - 1)
        return _DEMO_THEMES[idx % len(_DEMO_THEMES)]
    digest = hashlib.sha1(f"{shot_label}|{prompt}".encode("utf-8")).digest()
    return _DEMO_THEMES[digest[0] % len(_DEMO_THEMES)]


def _draw_vertical_gradient(
    size: tuple[int, int],
    top_rgb: tuple[int, int, int],
    bottom_rgb: tuple[int, int, int],
) -> Image.Image:
    width, height = size
    strip = Image.new("RGB", (1, height))
    pixels = strip.load()
    denom = max(1, height - 1)
    for y in range(height):
        t = y / denom
        pixels[0, y] = (
            int(top_rgb[0] + (bottom_rgb[0] - top_rgb[0]) * t),
            int(top_rgb[1] + (bottom_rgb[1] - top_rgb[1]) * t),
            int(top_rgb[2] + (bottom_rgb[2] - top_rgb[2]) * t),
        )
    return strip.resize((width, height), Image.Resampling.BILINEAR)


def _decorate_editorial_backdrop(
    base: Image.Image, theme: dict[str, Any]
) -> Image.Image:
    width, height = base.size
    canvas = base.convert("RGBA")
    overlay = Image.new("RGBA", (width, height), (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)

    horizon_y = int(height * 0.67)
    style = theme["style"]

    # Soft studio glow halo behind hero zone (use white RGB with alpha=0 to avoid dark blur fringe)
    glow_cx = int(width * 0.48)
    glow_cy = int(height * 0.44)
    glow_rx = int(width * 0.38)
    glow_ry = int(height * 0.26)
    glow_layer = Image.new("RGBA", (width, height), (255, 255, 255, 0))
    gdraw = ImageDraw.Draw(glow_layer)
    gdraw.ellipse(
        (glow_cx - glow_rx, glow_cy - glow_ry, glow_cx + glow_rx, glow_cy + glow_ry),
        fill=(255, 255, 255, 130),
    )
    glow_layer = glow_layer.filter(ImageFilter.GaussianBlur(radius=72))
    canvas = Image.alpha_composite(canvas, glow_layer)

    if style == "vanity":
        # Sunlit diagonal window light rays
        for offset in (-80, 120, 320):
            poly = [
                (offset, 0),
                (offset + 120, 0),
                (offset + 520, horizon_y),
                (offset + 340, horizon_y),
            ]
            draw.polygon(poly, fill=(255, 253, 246, 52))
    elif style == "tile":
        # Subtle minimalist ceramic tile grid on upper wall
        step = 108
        for x in range(0, width, step):
            draw.line([(x, 0), (x, horizon_y)], fill=(186, 198, 190, 82), width=2)
        for y in range(0, horizon_y, step):
            draw.line([(0, y), (width, y)], fill=(186, 198, 190, 82), width=2)
    elif style == "stone":
        # Organic horizontal travertine mineral veins
        for idx in range(14):
            y = int((idx + 0.5) * (horizon_y / 14))
            alpha = 26 if idx % 2 == 0 else 16
            draw.line([(0, y), (width, y + (idx % 3 - 1) * 14)], fill=(182, 160, 134, alpha), width=8)
    else:
        # Clean Cupertino curved studio sweep accent arch
        arch_margin = 92
        draw.rounded_rectangle(
            (arch_margin, int(height * 0.14), width - arch_margin, horizon_y + 120),
            radius=280,
            outline=(255, 255, 255, 130),
            width=4,
        )

    # Countertop / plinth horizon
    sr, sg, sb = theme["surface_rgb"]
    draw.rectangle((0, horizon_y, width, height), fill=(sr, sg, sb, 255))
    lr, lg, lb = theme["surface_line"]
    draw.line([(0, horizon_y), (width, horizon_y)], fill=(lr, lg, lb, 255), width=4)

    return Image.alpha_composite(canvas, overlay)


def _draw_amber_bottle_mockup(
    product_name: str, accent_rgb: tuple[int, int, int]
) -> Image.Image:
    # Draw at 2x resolution and downsample for crisp anti-aliased edges.
    w, h = 760, 1280
    layer = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    draw = ImageDraw.Draw(layer)

    # Contact shadow (matching RGB at alpha=0 prevents dark blur ring)
    shadow = Image.new("RGBA", (w, h), (52, 38, 26, 0))
    sdraw = ImageDraw.Draw(shadow)
    sdraw.ellipse((150, 1110, 610, 1198), fill=(52, 38, 26, 72))
    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=22))
    layer = Image.alpha_composite(layer, shadow)
    draw = ImageDraw.Draw(layer)

    # Pipette bulb (matte charcoal rubber)
    draw.rounded_rectangle((318, 92, 442, 265), radius=58, fill=(40, 38, 36, 255))
    draw.rounded_rectangle((334, 118, 366, 224), radius=16, fill=(78, 74, 70, 130))

    # Dropper collar (ribbed matte black)
    draw.rounded_rectangle((280, 240, 480, 342), radius=18, fill=(30, 29, 28, 255))
    for rx in range(298, 466, 16):
        draw.line([(rx, 256), (rx, 326)], fill=(68, 66, 63, 220), width=4)

    # Bottle neck
    draw.rounded_rectangle((306, 336, 454, 412), radius=12, fill=(138, 72, 22, 255))
    draw.rectangle((314, 342, 336, 408), fill=(214, 132, 56, 150))

    # Bottle shoulders + body (rich translucent amber glass)
    draw.rounded_rectangle((172, 396, 588, 1138), radius=112, fill=(142, 68, 18, 255))
    # Inner amber tone gradient overlay
    body_glow = Image.new("RGBA", (w, h), (192, 102, 28, 0))
    bdraw = ImageDraw.Draw(body_glow)
    bdraw.rounded_rectangle((204, 446, 556, 1106), radius=88, fill=(192, 102, 28, 210))
    bdraw.rounded_rectangle((244, 486, 430, 1068), radius=64, fill=(228, 146, 52, 95))
    body_glow = body_glow.filter(ImageFilter.GaussianBlur(radius=18))
    layer = Image.alpha_composite(layer, body_glow)
    draw = ImageDraw.Draw(layer)

    # Crisp glass specular highlights
    draw.rounded_rectangle((208, 482, 242, 1044), radius=16, fill=(255, 232, 198, 148))
    draw.rounded_rectangle((528, 524, 548, 1018), radius=10, fill=(255, 220, 176, 92))
    # Glass base rim
    draw.rounded_rectangle((196, 1086, 564, 1126), radius=20, fill=(92, 40, 10, 200))

    # Matte ivory minimalist label
    draw.rounded_rectangle((194, 594, 566, 996), radius=20, fill=(252, 249, 242, 255))
    draw.rounded_rectangle(
        (212, 612, 548, 978),
        radius=12,
        outline=(accent_rgb[0], accent_rgb[1], accent_rgb[2], 125),
        width=3,
    )

    label_font_sm = _load_font(26, bold=False)
    label_font_xs = _load_font(22, bold=False)
    max_label_w = 290

    draw.text((380, 668), "ATELIER STUDIO", fill=(118, 104, 88, 255), font=label_font_xs, anchor="mm")
    title = (product_name or "BOTANICAL SERUM").strip()
    words = title.split()
    lines: list[str] = []
    if len(words) <= 1 or len(title) <= 12:
        lines = [title[:18]]
    else:
        current = ""
        for word in words:
            candidate = f"{current} {word}".strip()
            if len(candidate) <= 12 or not current:
                current = candidate
            else:
                lines.append(current)
                current = word
        if current:
            lines.append(current)
        if len(lines) > 2:
            lines = [lines[0], " ".join(lines[1:])]

    # Pick largest bold font size that fits comfortably inside the inner label border
    label_font_md = _load_font(30, bold=True)
    for size in (40, 36, 32, 28, 24):
        candidate_font = _load_font(size, bold=True)
        if all(
            (draw.textbbox((0, 0), line, font=candidate_font)[2] - draw.textbbox((0, 0), line, font=candidate_font)[0])
            <= max_label_w
            for line in lines
        ):
            label_font_md = candidate_font
            break

    line_step = 48 if len(lines) == 2 else 44
    base_y = 770 - (len(lines) - 1) * (line_step // 2)
    for idx, line in enumerate(lines):
        draw.text((380, base_y + idx * line_step), line, fill=(36, 32, 28, 255), font=label_font_md, anchor="mm")

    draw.line([(312, 858), (448, 858)], fill=(accent_rgb[0], accent_rgb[1], accent_rgb[2], 170), width=3)
    draw.text((380, 902), "DAILY CARE", fill=(92, 82, 70, 255), font=label_font_sm, anchor="mm")
    draw.text((380, 946), "30 ML  /  1.0 FL OZ", fill=(138, 128, 114, 255), font=label_font_xs, anchor="mm")

    return layer.resize((494, 832), Image.Resampling.LANCZOS)


def _composite_product_card(product_img: Image.Image) -> Image.Image:
    card_w, card_h = 560, 700
    pad = 40
    total_w, total_h = card_w + pad * 2, card_h + pad * 2
    layer = Image.new("RGBA", (total_w, total_h), (0, 0, 0, 0))

    shadow = Image.new("RGBA", (total_w, total_h), (32, 34, 38, 0))
    sdraw = ImageDraw.Draw(shadow)
    sdraw.rounded_rectangle(
        (pad, pad + 18, pad + card_w, pad + card_h + 18),
        radius=36,
        fill=(32, 34, 38, 62),
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(radius=22))
    layer = Image.alpha_composite(layer, shadow)

    draw = ImageDraw.Draw(layer)
    draw.rounded_rectangle(
        (pad, pad, pad + card_w, pad + card_h),
        radius=36,
        fill=(255, 255, 255, 248),
        outline=(255, 255, 255, 255),
        width=4,
    )

    inner_pad = 24
    transposed = ImageOps.exif_transpose(product_img).convert("RGBA")
    fitted = ImageOps.contain(
        transposed,
        (card_w - inner_pad * 2, card_h - inner_pad * 2),
        Image.Resampling.LANCZOS,
    )
    white_bg = Image.new("RGBA", fitted.size, (255, 255, 255, 255))
    composited = Image.alpha_composite(white_bg, fitted)
    mask = Image.new("L", composited.size, 0)
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, composited.width, composited.height), radius=22, fill=255
    )
    fx = pad + (card_w - composited.width) // 2
    fy = pad + (card_h - composited.height) // 2
    layer.paste(composited, (fx, fy), mask)
    return layer


def _draw_pill(
    canvas: Image.Image,
    center_x: int,
    center_y: int,
    text: str,
    font: ImageFont.FreeTypeFont | ImageFont.ImageFont,
    bg_rgba: tuple[int, int, int, int],
    fg_rgb: tuple[int, int, int],
    pad_x: int = 28,
    pad_y: int = 14,
) -> None:
    overlay = Image.new("RGBA", canvas.size, (0, 0, 0, 0))
    draw = ImageDraw.Draw(overlay)
    bbox = draw.textbbox((0, 0), text, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    x0 = center_x - tw // 2 - pad_x
    x1 = center_x + tw // 2 + pad_x
    y0 = center_y - th // 2 - pad_y
    y1 = center_y + th // 2 + pad_y
    radius = (y1 - y0) // 2
    draw.rounded_rectangle(
        (x0, y0, x1, y1),
        radius=radius,
        fill=bg_rgba,
        outline=(255, 255, 255, 220),
        width=2,
    )
    draw.text((center_x, center_y), text, fill=(*fg_rgb, 255), font=font, anchor="mm")
    canvas.alpha_composite(overlay)


def render_demo_frame(
    out_file: Path,
    refs: list[Path] | None = None,
    shot_label: str = "",
    product_name: str = "",
    prompt: str = "",
    aspect: str = "9:16",
    theme_index: int | None = None,
) -> Path:
    """Render a bright editorial PNG demo frame (compositing a ref photo or amber bottle mockup)."""
    width, height = _ASPECT_SIZES.get(aspect, (1080, 1920))
    theme = _select_demo_theme(shot_label, prompt, theme_index)

    gradient = _draw_vertical_gradient(
        (width, height), theme["top_rgb"], theme["bottom_rgb"]
    )
    canvas = _decorate_editorial_backdrop(gradient, theme)

    # Keep hero and label inside top ~66% of 9:16 frame so burned-in ASS captions (MarginV=440) never overlap.
    hero_center_x = int(width * 0.47) if aspect == "9:16" else width // 2
    hero_bottom_y = int(height * 0.61) if aspect == "9:16" else int(height * 0.78)

    loaded_ref: Image.Image | None = None
    for ref in refs or []:
        ref_path = Path(ref)
        if ref_path.is_file():
            try:
                with Image.open(ref_path) as img:
                    loaded_ref = ImageOps.exif_transpose(img).convert("RGBA")
                break
            except OSError:
                continue

    if loaded_ref is not None:
        hero = _composite_product_card(loaded_ref)
    else:
        hero = _draw_amber_bottle_mockup(product_name, theme["accent_rgb"])

    paste_x = hero_center_x - hero.width // 2
    paste_y = max(int(height * 0.14), hero_bottom_y - hero.height)
    canvas.alpha_composite(hero, dest=(paste_x, paste_y))

    # Top editorial pill inside safe zone
    badge_text = f"{shot_label.strip().upper()}  ·  {theme['name']}" if shot_label.strip() else theme["name"]
    badge_font = _load_font(26, bold=True)
    _draw_pill(
        canvas,
        center_x=hero_center_x,
        center_y=int(height * 0.10),
        text=badge_text[:40],
        font=badge_font,
        bg_rgba=theme["pill_bg"],
        fg_rgb=theme["pill_fg"],
    )

    # Product caption pill inside top ~66% safe zone above burned-in TikTok .ass captions
    caption = product_name.strip()
    if caption:
        cap_font = _load_font(32, bold=True)
        _draw_pill(
            canvas,
            center_x=hero_center_x,
            center_y=int(height * 0.645) if aspect == "9:16" else int(height * 0.87),
            text=caption[:34],
            font=cap_font,
            bg_rgba=theme["pill_bg"],
            fg_rgb=theme["pill_fg"],
            pad_x=34,
            pad_y=16,
        )

    out_path = Path(out_file)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    canvas.convert("RGB").save(out_path, format="PNG")
    return out_path


def render_demo_clip(
    initial_frame: Path,
    out_file: Path,
    duration_sec: float = 4.0,
    aspect: str = "9:16",
    fps: int = 30,
    include_silent_audio: bool = True,
) -> Path:
    """Render an H.264 yuv420p demo clip with subtle zoompan motion and optional silent AAC audio."""
    ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise GflowError("ffmpeg is not installed or not on PATH", exit_code=127)

    src = Path(initial_frame)
    if not src.is_file():
        raise GflowError(f"Initial frame does not exist: {src}")

    width, height = _ASPECT_SIZES.get(aspect, (1080, 1920))
    dur = max(0.5, float(duration_sec))
    total_frames = max(1, int(round(dur * fps)))
    pre_w = int(round(width * 1.2))
    pre_h = int(round(height * 1.2))
    step = round(0.06 / total_frames, 6)

    vf = (
        f"scale={pre_w}:{pre_h}:force_original_aspect_ratio=increase,"
        f"crop={pre_w}:{pre_h},"
        f"zoompan=z='min(zoom+{step},1.06)':"
        f"x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':"
        f"d={total_frames}:s={width}x{height}:fps={fps},"
        "format=yuv420p"
    )

    out_path = Path(out_file)
    out_path.parent.mkdir(parents=True, exist_ok=True)

    cmd = [ffmpeg, "-y", "-hide_banner", "-loglevel", "error", "-i", str(src)]
    if include_silent_audio:
        cmd.extend(
            [
                "-f",
                "lavfi",
                "-i",
                "anullsrc=channel_layout=stereo:sample_rate=44100",
                "-vf",
                vf,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-t",
                f"{dur:.3f}",
                "-shortest",
                "-movflags",
                "+faststart",
                str(out_path),
            ]
        )
    else:
        cmd.extend(
            [
                "-vf",
                vf,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
                "-an",
                "-t",
                f"{dur:.3f}",
                "-movflags",
                "+faststart",
                str(out_path),
            ]
        )

    try:
        proc = subprocess.run(cmd, capture_output=True, text=True, timeout=120)
    except subprocess.TimeoutExpired as exc:
        raise GflowError(
            "ffmpeg demo clip rendering timed out after 120s",
            exit_code=124,
        ) from exc
    if proc.returncode != 0:
        raise GflowError(
            f"ffmpeg demo clip rendering failed: {(proc.stderr or '').strip()[:400]}",
            exit_code=proc.returncode,
        )
    return out_path


class GflowRunner:
    """Per-profile sequential queue runner for gflow-cli with rich demo-mode rendering."""

    def __init__(
        self,
        demo_mode: bool = False,
        exec_fn: Callable[..., Any] | None = None,
        gflow_bin: str = "gflow",
        timeout_sec: int = 300,
    ) -> None:
        self.demo_mode = demo_mode
        self.exec_fn = exec_fn
        self.gflow_bin = gflow_bin
        self.timeout_sec = int(timeout_sec)
        self._locks: dict[str, asyncio.Lock] = {}

    def _profile_lock(self, profile: str) -> asyncio.Lock:
        key = (profile or "default").strip() or "default"
        lock = self._locks.get(key)
        if lock is None:
            lock = asyncio.Lock()
            self._locks[key] = lock
        return lock

    async def _run_cmd(
        self, cmd: list[str], profile: str
    ) -> subprocess.CompletedProcess[str]:
        async with self._profile_lock(profile):
            if self.exec_fn is not None:
                if inspect.iscoroutinefunction(self.exec_fn):
                    result = await self.exec_fn(cmd)
                else:
                    result = await asyncio.to_thread(self.exec_fn, cmd)
                    if inspect.isawaitable(result):
                        result = await result
            else:
                bin_path = shutil.which(self.gflow_bin)
                if not bin_path:
                    raise GflowError(
                        "gflow CLI is not installed or not on PATH",
                        signed_out=False,
                        exit_code=127,
                    )
                resolved_cmd = [bin_path, *cmd[1:]]
                try:
                    result = await asyncio.to_thread(
                        subprocess.run,
                        resolved_cmd,
                        capture_output=True,
                        text=True,
                        timeout=self.timeout_sec,
                    )
                except subprocess.TimeoutExpired as exc:
                    raise GflowError(
                        f"gflow CLI timed out after {self.timeout_sec}s",
                        signed_out=False,
                        exit_code=124,
                    ) from exc

        if not all(hasattr(result, attr) for attr in ("returncode", "stdout", "stderr")):
            raise GflowError("Custom gflow exec_fn must return a CompletedProcess-like object")

        if result.returncode != 0:
            combined = f"{result.stderr or ''}\n{result.stdout or ''}".strip()
            raise GflowError(
                f"gflow failed (exit {result.returncode}): {combined[:400] or 'unknown error'}",
                signed_out=_is_auth_error(combined),
                exit_code=int(result.returncode),
            )
        return result

    async def create_project(self, title: str, profile: str = "default") -> str:
        """Create a Google Flow project scoped to a single run and Chrome profile."""
        if not title or not title.strip():
            raise ValueError("title must not be empty")
        clean_profile = (profile or "").strip()
        if not clean_profile:
            raise ValueError("profile must not be empty")
        if self.demo_mode:
            async with self._profile_lock(clean_profile):
                digest = hashlib.sha1(f"{clean_profile}:{title}".encode("utf-8")).hexdigest()[:8]
                return f"demo-proj-{digest}"

        cmd = [
            self.gflow_bin,
            "project",
            "create",
            "--title",
            title.strip(),
            "--profile",
            clean_profile,
            "--json",
        ]
        result = await self._run_cmd(cmd, profile=clean_profile)
        stdout = (result.stdout or "").strip()
        try:
            payload = json.loads(stdout)
        except json.JSONDecodeError as exc:
            raise GflowError(
                f"Could not parse JSON from gflow project create: {stdout[:200]}"
            ) from exc

        if isinstance(payload, dict):
            for key in ("project_id", "id", "projectId"):
                val = payload.get(key)
                if isinstance(val, str) and val.strip():
                    return val.strip()
            nested = payload.get("data")
            if isinstance(nested, dict):
                for key in ("project_id", "id", "projectId"):
                    val = nested.get(key)
                    if isinstance(val, str) and val.strip():
                        return val.strip()

        raise GflowError(f"gflow project create response missing project id: {stdout[:200]}")

    async def generate_image_i2i(
        self,
        prompt: str,
        refs: list[Path],
        out_file: Path,
        project_id: str,
        profile: str = "default",
        model: str = "nano3",
        aspect: str = "9:16",
        shot_label: str = "",
        product_name: str = "",
    ) -> Path:
        """Generate a keyframe via `gflow image i2i` (or Pillow demo renderer)."""
        target = Path(out_file)
        target.parent.mkdir(parents=True, exist_ok=True)
        if self.demo_mode:
            async with self._profile_lock(profile):
                await asyncio.to_thread(
                    render_demo_frame,
                    target,
                    refs=refs,
                    shot_label=shot_label,
                    product_name=product_name,
                    prompt=prompt,
                    aspect=aspect,
                )
            return target

        cmd = build_image_i2i_cmd(
            prompt=prompt,
            refs=refs,
            out_file=target,
            project_id=project_id,
            profile=profile,
            model=model,
            aspect=aspect,
            gflow_bin=self.gflow_bin,
        )
        await self._run_cmd(cmd, profile=profile)
        if self.exec_fn is None and not target.is_file():
            raise GflowError(f"gflow image i2i did not create output file: {target}")
        return target

    async def generate_video_i2v(
        self,
        initial_frame: Path,
        prompt: str,
        out_file: Path,
        project_id: str,
        profile: str = "default",
        model: str = "omni-1.2",
        duration_sec: int | None = None,
        aspect: str = "9:16",
    ) -> Path:
        """Generate a video clip via `gflow video i2v` (or ffmpeg zoompan demo renderer)."""
        target = Path(out_file)
        target.parent.mkdir(parents=True, exist_ok=True)
        if self.demo_mode:
            if duration_sec is None:
                dur = 4.0
            else:
                dur = float(max(OMNI_MIN_DURATION, min(OMNI_MAX_DURATION, int(round(duration_sec)))))
            async with self._profile_lock(profile):
                await asyncio.to_thread(
                    render_demo_clip,
                    initial_frame,
                    target,
                    duration_sec=dur,
                    aspect=aspect,
                )
            return target

        cmd = build_video_i2v_cmd(
            initial_frame=initial_frame,
            prompt=prompt,
            out_file=target,
            project_id=project_id,
            profile=profile,
            model=model,
            duration_sec=duration_sec,
            aspect=aspect,
            gflow_bin=self.gflow_bin,
        )
        await self._run_cmd(cmd, profile=profile)
        if self.exec_fn is None and not target.is_file():
            raise GflowError(f"gflow video i2v did not create output file: {target}")
        return target

    async def preflight_check(self, profile: str = "default") -> dict[str, Any]:
        """Inspect installed CLIs and (when available) gflow auth/credits safely."""
        gflow_path = shutil.which(self.gflow_bin)
        agy_path = shutil.which("agy")
        ffmpeg_path = shutil.which("ffmpeg")
        ffprobe_path = shutil.which("ffprobe")
        ytdlp_path = shutil.which("yt-dlp")
        if not ytdlp_path:
            venv_ytdlp = Path(sys.executable).parent / "yt-dlp"
            if venv_ytdlp.is_file():
                ytdlp_path = str(venv_ytdlp)
        ytdlp_spec = importlib.util.find_spec("yt_dlp") if not ytdlp_path else None
        ytdlp_installed = bool(ytdlp_path) or ytdlp_spec is not None
        if not ytdlp_path and ytdlp_spec is not None:
            ytdlp_path = "python -m yt_dlp"

        status: dict[str, Any] = {
            "profile": profile,
            "demo_mode": self.demo_mode,
            "gflow": {
                "installed": bool(gflow_path),
                "path": gflow_path,
                "authenticated": False,
                "credits": None,
                "doctor": None,
                "error": None,
            },
            "agy": {
                "installed": bool(agy_path),
                "path": agy_path,
                "version": None,
                "error": None,
            },
            "ffmpeg": {"installed": bool(ffmpeg_path), "path": ffmpeg_path},
            "ffprobe": {"installed": bool(ffprobe_path), "path": ffprobe_path},
            "yt_dlp": {"installed": ytdlp_installed, "path": ytdlp_path},
            "ready": False,
        }

        if gflow_path and not self.demo_mode:
            try:
                doc = await self._run_cmd(
                    [self.gflow_bin, "doctor", "--profile", profile], profile=profile
                )
                status["gflow"]["doctor"] = (doc.stdout or "").strip()[:400]
            except GflowError as exc:
                status["gflow"]["error"] = str(exc)

            try:
                auth = await self._run_cmd(
                    [self.gflow_bin, "auth", "status", "--profile", profile],
                    profile=profile,
                )
                auth_text = f"{auth.stdout or ''}\n{auth.stderr or ''}".strip()
                status["gflow"]["authenticated"] = not _is_auth_error(auth_text)
            except GflowError as exc:
                status["gflow"]["authenticated"] = False
                if status["gflow"]["error"] is None:
                    status["gflow"]["error"] = str(exc)

            if status["gflow"]["authenticated"]:
                try:
                    cred = await self._run_cmd(
                        [
                            self.gflow_bin,
                            "credits",
                            "user",
                            "--profile",
                            profile,
                            "--json",
                        ],
                        profile=profile,
                    )
                    status["gflow"]["credits"] = json.loads((cred.stdout or "{}").strip())
                except (GflowError, json.JSONDecodeError):
                    pass

        if agy_path and not self.demo_mode:
            try:
                proc = await asyncio.to_thread(
                    subprocess.run,
                    [agy_path, "--version"],
                    capture_output=True,
                    text=True,
                    timeout=15,
                )
                if proc.returncode == 0:
                    status["agy"]["version"] = (proc.stdout or "").strip()[:120]
                else:
                    status["agy"]["error"] = (proc.stderr or "").strip()[:200]
            except (OSError, subprocess.TimeoutExpired) as exc:
                status["agy"]["error"] = str(exc)

        status["ready"] = bool(
            ffmpeg_path
            and ffprobe_path
            and (
                self.demo_mode
                or (
                    gflow_path
                    and status["gflow"]["authenticated"]
                    and agy_path
                    and ytdlp_installed
                )
            )
        )
        return status
