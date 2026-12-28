use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use sha1::{Digest, Sha1};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_REF_EDGE: u32 = 1600;

fn load_system_font() -> Option<FontArc> {
    static CACHED_FONT: OnceLock<Option<FontArc>> = OnceLock::new();
    CACHED_FONT
        .get_or_init(|| {
            let candidates = [
                "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                "/usr/share/fonts/truetype/freefont/FreeSansBold.ttf",
                "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
                "C:\\Windows\\Fonts\\segoeuib.ttf",
                "C:\\Windows\\Fonts\\arialbd.ttf",
            ];
            for path in candidates {
                if let Ok(bytes) = fs::read(path) {
                    if let Ok(font) = FontArc::try_from_vec(bytes) {
                        return Some(font);
                    }
                }
            }
            None
        })
        .clone()
}

fn blend_pixel(dst: &mut Rgba<u8>, src: Rgba<u8>) {
    let sa = src[3] as f32 / 255.0;
    if sa <= 0.0 {
        return;
    }
    if sa >= 1.0 {
        *dst = src;
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        return;
    }
    for i in 0..3 {
        let sc = src[i] as f32 / 255.0;
        let dc = dst[i] as f32 / 255.0;
        let out_c = (sc * sa + dc * da * (1.0 - sa)) / out_a;
        dst[i] = (out_c.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    dst[3] = (out_a.clamp(0.0, 1.0) * 255.0).round() as u8;
}

pub fn fill_rect(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let sx = x0.clamp(0, w);
    let sy = y0.clamp(0, h);
    let ex = x1.clamp(0, w);
    let ey = y1.clamp(0, h);
    for y in sy..ey {
        for x in sx..ex {
            blend_pixel(img.get_pixel_mut(x as u32, y as u32), color);
        }
    }
}

pub fn fill_rounded_rect(
    img: &mut RgbaImage,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    radius: i32,
    color: Rgba<u8>,
) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let sx = x0.clamp(0, w);
    let sy = y0.clamp(0, h);
    let ex = x1.clamp(0, w);
    let ey = y1.clamp(0, h);
    let r = radius.max(0).min((x1 - x0) / 2).min((y1 - y0) / 2);
    let r2 = (r * r) as f32;

    for y in sy..ey {
        for x in sx..ex {
            let cx = if x < x0 + r {
                x0 + r
            } else if x >= x1 - r {
                x1 - r - 1
            } else {
                x
            };
            let cy = if y < y0 + r {
                y0 + r
            } else if y >= y1 - r {
                y1 - r - 1
            } else {
                y
            };
            let dx = (x - cx) as f32;
            let dy = (y - cy) as f32;
            if dx * dx + dy * dy <= r2 {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), color);
            }
        }
    }
}

pub fn fill_ellipse(img: &mut RgbaImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba<u8>) {
    let w = img.width() as i32;
    let h = img.height() as i32;
    let rx = (x1 - x0) as f32 / 2.0;
    let ry = (y1 - y0) as f32 / 2.0;
    if rx <= 0.5 || ry <= 0.5 {
        return;
    }
    let cx = x0 as f32 + rx;
    let cy = y0 as f32 + ry;
    let sx = x0.clamp(0, w);
    let sy = y0.clamp(0, h);
    let ex = x1.clamp(0, w);
    let ey = y1.clamp(0, h);

    for y in sy..ey {
        for x in sx..ex {
            let nx = (x as f32 + 0.5 - cx) / rx;
            let ny = (y as f32 + 0.5 - cy) / ry;
            if nx * nx + ny * ny <= 1.0 {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), color);
            }
        }
    }
}

pub fn draw_text_rgba(
    img: &mut RgbaImage,
    text: &str,
    x: i32,
    y: i32,
    px_size: f32,
    color: Rgba<u8>,
    centered: bool,
) {
    if text.is_empty() {
        return;
    }
    if let Some(font) = load_system_font() {
        let scale = PxScale::from(px_size.max(8.0));
        let scaled = font.as_scaled(scale);
        let mut glyphs = Vec::new();
        let mut caret_x = 0.0f32;
        let mut prev_id = None;
        for ch in text.chars() {
            let gid = scaled.glyph_id(ch);
            if let Some(prev) = prev_id {
                caret_x += scaled.kern(prev, gid);
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(caret_x, scaled.ascent()));
            caret_x += scaled.h_advance(gid);
            prev_id = Some(gid);
            glyphs.push(glyph);
        }
        let total_w = caret_x;
        let total_h = scaled.ascent() - scaled.descent();
        let base_x = if centered {
            x as f32 - total_w / 2.0
        } else {
            x as f32
        };
        let base_y = if centered {
            y as f32 - total_h / 2.0
        } else {
            y as f32
        };

        let w = img.width() as i32;
        let h = img.height() as i32;
        for mut g in glyphs {
            g.position.x += base_x;
            g.position.y += base_y;
            if let Some(outlined) = font.outline_glyph(g) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= 0 && px < w && py >= 0 && py < h {
                        let alpha = ((color[3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                        if alpha > 0 {
                            blend_pixel(
                                img.get_pixel_mut(px as u32, py as u32),
                                Rgba([color[0], color[1], color[2], alpha]),
                            );
                        }
                    }
                });
            }
        }
    } else {
        // Minimal block fallback when no system TTF is present
        let block_w = ((px_size * 0.55) as i32).max(4);
        let block_h = (px_size as i32).max(8);
        let total_w = block_w * (text.chars().count() as i32);
        let sx = if centered { x - total_w / 2 } else { x };
        let sy = if centered { y - block_h / 2 } else { y };
        fill_rounded_rect(img, sx, sy, sx + total_w, sy + block_h, 3, color);
    }
}

pub fn draw_vertical_gradient(
    width: u32,
    height: u32,
    top_rgb: [u8; 3],
    bottom_rgb: [u8; 3],
) -> RgbaImage {
    let mut img = RgbaImage::new(width, height);
    let denom = (height.saturating_sub(1)).max(1) as f32;
    for y in 0..height {
        let t = y as f32 / denom;
        let r = (top_rgb[0] as f32 * (1.0 - t) + bottom_rgb[0] as f32 * t).round() as u8;
        let g = (top_rgb[1] as f32 * (1.0 - t) + bottom_rgb[1] as f32 * t).round() as u8;
        let b = (top_rgb[2] as f32 * (1.0 - t) + bottom_rgb[2] as f32 * t).round() as u8;
        let px = Rgba([r, g, b, 255]);
        for x in 0..width {
            img.put_pixel(x, y, px);
        }
    }
    img
}

pub fn verify_image_bytes(path: &Path) -> Result<(u32, u32), String> {
    let img = image::open(path).map_err(|e| format!("Invalid image file: {e}"))?;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return Err("Image has zero dimensions".to_string());
    }
    Ok((w, h))
}

pub fn normalize_image_to_png(src_path: &Path, dest_path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let img = image::open(src_path).map_err(|e| format!("Failed to open image: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut composited = RgbaImage::from_pixel(w, h, Rgba([246, 244, 240, 255]));
    for y in 0..h {
        for x in 0..w {
            blend_pixel(composited.get_pixel_mut(x, y), *rgba.get_pixel(x, y));
        }
    }
    let dyn_img = DynamicImage::ImageRgba8(composited);
    let resized = if w.max(h) > MAX_REF_EDGE {
        dyn_img.resize(MAX_REF_EDGE, MAX_REF_EDGE, FilterType::Lanczos3)
    } else {
        dyn_img
    };
    resized
        .to_rgb8()
        .save_with_format(dest_path, ImageFormat::Png)
        .map_err(|e| format!("Failed to save normalized PNG: {e}"))?;
    Ok(dest_path.to_path_buf())
}

pub fn crop_with_safe_margin(
    src_path: &Path,
    dest_path: &Path,
    bbox: Option<[f64; 4]>,
    margin_ratio: f64,
) -> Result<PathBuf, String> {
    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let img = image::open(src_path).map_err(|e| format!("Failed to open image: {e}"))?;
    let (w, h) = img.dimensions();
    let mut cropped = img;
    if let Some([mut x1, mut y1, mut x2, mut y2]) = bbox {
        if x1.abs().max(y1.abs()).max(x2.abs()).max(y2.abs()) <= 1.05 {
            x1 *= w as f64;
            x2 *= w as f64;
            y1 *= h as f64;
            y2 *= h as f64;
        }
        if x2 > x1 + 8.0 && y2 > y1 + 8.0 {
            let pad_x = (x2 - x1) * margin_ratio;
            let pad_y = (y2 - y1) * margin_ratio;
            let cx0 = ((x1 - pad_x).round() as i64).max(0) as u32;
            let cy0 = ((y1 - pad_y).round() as i64).max(0) as u32;
            let cx1 = ((x2 + pad_x).round() as i64).min(w as i64).max(cx0 as i64 + 1) as u32;
            let cy1 = ((y2 + pad_y).round() as i64).min(h as i64).max(cy0 as i64 + 1) as u32;
            if cx1 > cx0 && cy1 > cy0 && cx0 < w && cy0 < h {
                cropped = cropped.crop_imm(cx0, cy0, (cx1 - cx0).min(w - cx0), (cy1 - cy0).min(h - cy0));
            }
        }
    }
    cropped
        .to_rgb8()
        .save_with_format(dest_path, ImageFormat::Png)
        .map_err(|e| format!("Failed to save cropped PNG: {e}"))?;
    Ok(dest_path.to_path_buf())
}

pub fn generate_starter_avatar(
    target_path: &Path,
    name: &str,
    palette: ([u8; 3], [u8; 3], [u8; 3]),
) -> Result<(), String> {
    if target_path.exists() {
        return Ok(());
    }
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let (top_rgb, bottom_rgb, accent_rgb) = palette;
    let size = 400u32;
    let mut img = draw_vertical_gradient(size, size, top_rgb, bottom_rgb);

    fill_ellipse(&mut img, 55, 45, 345, 335, Rgba([255, 255, 255, 115]));
    fill_ellipse(
        &mut img,
        138,
        98,
        262,
        222,
        Rgba([accent_rgb[0], accent_rgb[1], accent_rgb[2], 215]),
    );
    fill_ellipse(
        &mut img,
        82,
        232,
        318,
        450,
        Rgba([accent_rgb[0], accent_rgb[1], accent_rgb[2], 215]),
    );

    fill_ellipse(&mut img, 276, 276, 364, 364, Rgba([255, 255, 255, 238]));
    let initial: String = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "V".to_string());
    draw_text_rgba(
        &mut img,
        &initial,
        320,
        320,
        46.0,
        Rgba([accent_rgb[0], accent_rgb[1], accent_rgb[2], 255]),
        true,
    );

    DynamicImage::ImageRgba8(img)
        .to_rgb8()
        .save_with_format(target_path, ImageFormat::Png)
        .map_err(|e| format!("Failed to save avatar: {e}"))
}

pub fn create_neutral_seed_png(target_path: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let (w, h) = (768u32, 1344u32);
    let mut img = RgbaImage::from_pixel(w, h, Rgba([244, 238, 229, 255]));
    fill_rounded_rect(&mut img, 56, 80, 712, 1264, 56, Rgba([250, 246, 240, 255]));
    fill_ellipse(&mut img, 144, 250, 624, 730, Rgba([235, 225, 212, 255]));
    let sil = Rgba([138, 126, 118, 255]);
    fill_ellipse(&mut img, 286, 360, 482, 578, sil);
    fill_rounded_rect(&mut img, 344, 548, 424, 652, 24, sil);
    fill_ellipse(&mut img, 156, 622, 612, 1190, sil);
    fill_rounded_rect(&mut img, 156, 980, 612, 1150, 48, Rgba([250, 246, 240, 255]));

    DynamicImage::ImageRgba8(img)
        .to_rgb8()
        .save_with_format(target_path, ImageFormat::Png)
        .map_err(|e| format!("Failed to save neutral seed PNG: {e}"))?;
    Ok(target_path.to_path_buf())
}

pub fn render_scene_card(
    out_png: &Path,
    bg_rgb: [u8; 3],
    accent_rgb: [u8; 3],
    card_rgb: [u8; 3],
    title: &str,
    subtitle: &str,
    fg_rgb: [u8; 3],
) -> Result<(), String> {
    if let Some(parent) = out_png.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let (w, h) = (1080u32, 1920u32);
    let mut img = RgbaImage::from_pixel(w, h, Rgba([bg_rgb[0], bg_rgb[1], bg_rgb[2], 255]));
    fill_rect(
        &mut img,
        0,
        (h as f32 * 0.68) as i32,
        w as i32,
        h as i32,
        Rgba([accent_rgb[0], accent_rgb[1], accent_rgb[2], 255]),
    );
    fill_ellipse(
        &mut img,
        140,
        220,
        940,
        1020,
        Rgba([card_rgb[0], card_rgb[1], card_rgb[2], 255]),
    );
    fill_rounded_rect(&mut img, 360, 420, 720, 1240, 64, Rgba([142, 68, 18, 255]));
    fill_rounded_rect(&mut img, 430, 310, 650, 430, 24, Rgba([32, 30, 28, 255]));
    fill_rounded_rect(&mut img, 390, 620, 690, 980, 18, Rgba([252, 249, 242, 255]));

    draw_text_rgba(&mut img, title, 540, 760, 62.0, Rgba([34, 30, 26, 255]), true);
    draw_text_rgba(
        &mut img,
        subtitle,
        540,
        848,
        36.0,
        Rgba([104, 92, 78, 255]),
        true,
    );
    draw_text_rgba(
        &mut img,
        "VIDEOLAB DEMO SOURCE",
        540,
        1460,
        36.0,
        Rgba([fg_rgb[0], fg_rgb[1], fg_rgb[2], 255]),
        true,
    );

    DynamicImage::ImageRgba8(img)
        .to_rgb8()
        .save_with_format(out_png, ImageFormat::Png)
        .map_err(|e| format!("Failed to save scene card PNG: {e}"))
}

pub fn build_contact_sheet(
    tile_entries: &[(f64, PathBuf)],
    out_path: &Path,
) -> Result<PathBuf, String> {
    if tile_entries.is_empty() {
        return Err("No tiles provided for contact sheet".to_string());
    }
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let count = tile_entries.len();
    let cols: u32 = if count <= 4 { 2 } else { 3 };
    let rows: u32 = ((count as f32) / (cols as f32)).ceil().max(1.0) as u32;
    let (tile_w, tile_h, gutter) = (320u32, 568u32, 12u32);
    let sheet_w = cols * tile_w + (cols + 1) * gutter;
    let sheet_h = rows * tile_h + (rows + 1) * gutter;

    let mut canvas = RgbaImage::from_pixel(sheet_w, sheet_h, Rgba([24, 26, 30, 255]));

    for (idx, (ts, frame_path)) in tile_entries.iter().enumerate() {
        let row = (idx as u32) / cols;
        let col = (idx as u32) % cols;
        let x0 = gutter + col * (tile_w + gutter);
        let y0 = gutter + row * (tile_h + gutter);

        fill_rect(
            &mut canvas,
            x0 as i32,
            y0 as i32,
            (x0 + tile_w) as i32,
            (y0 + tile_h) as i32,
            Rgba([32, 34, 38, 255]),
        );

        if let Ok(tile_img) = image::open(frame_path) {
            let resized = tile_img.resize(tile_w, tile_h, FilterType::Triangle).to_rgba8();
            let ox = x0 + (tile_w.saturating_sub(resized.width())) / 2;
            let oy = y0 + (tile_h.saturating_sub(resized.height())) / 2;
            for ty in 0..resized.height() {
                for tx in 0..resized.width() {
                    if ox + tx < sheet_w && oy + ty < sheet_h {
                        canvas.put_pixel(ox + tx, oy + ty, *resized.get_pixel(tx, ty));
                    }
                }
            }
        }

        let label = format!("#{} - {:.1}s", idx + 1, ts);
        fill_rounded_rect(
            &mut canvas,
            x0 as i32 + 10,
            y0 as i32 + 10,
            x0 as i32 + 150,
            y0 as i32 + 46,
            10,
            Rgba([16, 18, 22, 220]),
        );
        draw_text_rgba(
            &mut canvas,
            &label,
            x0 as i32 + 20,
            y0 as i32 + 15,
            22.0,
            Rgba([248, 250, 252, 255]),
            false,
        );
    }

    DynamicImage::ImageRgba8(canvas)
        .to_rgb8()
        .save_with_format(out_path, ImageFormat::Jpeg)
        .map_err(|e| format!("Failed to save contact sheet JPEG: {e}"))?;
    Ok(out_path.to_path_buf())
}

pub fn render_demo_frame(
    out_file: &Path,
    refs: &[PathBuf],
    shot_label: &str,
    product_name: &str,
    prompt: &str,
    aspect: &str,
) -> Result<PathBuf, String> {
    if let Some(parent) = out_file.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let (w, h) = match aspect {
        "1:1" => (1080u32, 1080u32),
        "16:9" => (1920u32, 1080u32),
        "4:5" => (1080u32, 1350u32),
        _ => (1080u32, 1920u32),
    };

    let themes: [([u8; 3], [u8; 3], [u8; 3], [u8; 3]); 4] = [
        ([250, 246, 241], [236, 226, 212], [244, 240, 234], [176, 128, 76]),
        ([241, 245, 242], [222, 231, 225], [228, 215, 196], [74, 107, 94]),
        ([247, 242, 234], [228, 214, 196], [233, 222, 206], [146, 114, 82]),
        ([245, 247, 250], [226, 233, 242], [249, 250, 252], [64, 92, 132]),
    ];

    let idx = shot_label
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<usize>()
        .ok()
        .map(|n| n.saturating_sub(1) % themes.len())
        .unwrap_or_else(|| {
            let mut hasher = Sha1::new();
            hasher.update(shot_label.as_bytes());
            hasher.update(prompt.as_bytes());
            (hasher.finalize()[0] as usize) % themes.len()
        });

    let (top_rgb, bot_rgb, surf_rgb, accent_rgb) = themes[idx];
    let mut canvas = draw_vertical_gradient(w, h, top_rgb, bot_rgb);

    // Editorial tabletop surface in lower third (respecting bottom 22% safe zone)
    let table_y = (h as f32 * 0.66) as i32;
    fill_rect(
        &mut canvas,
        0,
        table_y,
        w as i32,
        h as i32,
        Rgba([surf_rgb[0], surf_rgb[1], surf_rgb[2], 255]),
    );
    fill_ellipse(
        &mut canvas,
        (w as f32 * 0.16) as i32,
        (h as f32 * 0.18) as i32,
        (w as f32 * 0.84) as i32,
        (h as f32 * 0.64) as i32,
        Rgba([255, 255, 255, 110]),
    );

    // Paste product reference photo cleanly in upper-middle hero safe zone if available
    let mut pasted_ref = false;
    for r in refs {
        if r.is_file() {
            if let Ok(ref_img) = image::open(r) {
                let max_box_w = (w as f32 * 0.56) as u32;
                let max_box_h = (h as f32 * 0.44) as u32;
                let fitted = ref_img
                    .resize(max_box_w, max_box_h, FilterType::Lanczos3)
                    .to_rgba8();
                let ox = (w.saturating_sub(fitted.width())) / 2;
                let oy = ((h as f32 * 0.24) as u32).min(h.saturating_sub(fitted.height()));

                // Soft shadow card behind hero product
                fill_rounded_rect(
                    &mut canvas,
                    ox as i32 - 16,
                    oy as i32 - 16,
                    (ox + fitted.width()) as i32 + 16,
                    (oy + fitted.height()) as i32 + 16,
                    28,
                    Rgba([255, 255, 255, 225]),
                );
                for py in 0..fitted.height() {
                    for px in 0..fitted.width() {
                        blend_pixel(
                            canvas.get_pixel_mut(ox + px, oy + py),
                            *fitted.get_pixel(px, py),
                        );
                    }
                }
                pasted_ref = true;
                break;
            }
        }
    }

    if !pasted_ref {
        // Minimal bottle silhouette fallback
        let cx = (w / 2) as i32;
        fill_rounded_rect(
            &mut canvas,
            cx - 140,
            (h as f32 * 0.28) as i32,
            cx + 140,
            (h as f32 * 0.62) as i32,
            48,
            Rgba([accent_rgb[0], accent_rgb[1], accent_rgb[2], 240]),
        );
        fill_rounded_rect(
            &mut canvas,
            cx - 115,
            (h as f32 * 0.36) as i32,
            cx + 115,
            (h as f32 * 0.54) as i32,
            18,
            Rgba([252, 250, 246, 255]),
        );
    }

    // Subtle top-left editorial badge
    let badge_label = if shot_label.trim().is_empty() {
        "DEMO FRAME"
    } else {
        shot_label.trim()
    };
    fill_rounded_rect(&mut canvas, 56, 64, 300, 126, 24, Rgba([255, 255, 255, 215]));
    draw_text_rgba(
        &mut canvas,
        badge_label,
        82,
        79,
        28.0,
        Rgba([46, 40, 36, 255]),
        false,
    );

    if !product_name.trim().is_empty() {
        let short_name: String = product_name.trim().chars().take(28).collect();
        fill_rounded_rect(
            &mut canvas,
            140,
            table_y + 38,
            w as i32 - 190,
            table_y + 114,
            24,
            Rgba([255, 255, 255, 225]),
        );
        draw_text_rgba(
            &mut canvas,
            &short_name,
            (w as i32 - 50) / 2,
            table_y + 76,
            30.0,
            Rgba([38, 36, 34, 255]),
            true,
        );
    }

    DynamicImage::ImageRgba8(canvas)
        .to_rgb8()
        .save_with_format(out_file, ImageFormat::Png)
        .map_err(|e| format!("Failed to save demo frame PNG: {e}"))?;
    Ok(out_file.to_path_buf())
}

pub fn render_app_icon_rgba(size: u32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(size, size, Rgba([0, 0, 0, 0]));
    let pad = (size as f32 * 0.08) as i32;
    let radius = (size as f32 * 0.225) as i32;
    let top_rgb = [10u8, 132, 255];
    let bot_rgb = [0u8, 102, 214];
    let s = size as i32;
    let r = radius.max(1);
    let r2 = (r * r) as f32;

    for y in pad..(s - pad) {
        let t = (y - pad) as f32 / ((s - 2 * pad - 1).max(1) as f32);
        let cr = (top_rgb[0] as f32 * (1.0 - t) + bot_rgb[0] as f32 * t).round() as u8;
        let cg = (top_rgb[1] as f32 * (1.0 - t) + bot_rgb[1] as f32 * t).round() as u8;
        let cb = (top_rgb[2] as f32 * (1.0 - t) + bot_rgb[2] as f32 * t).round() as u8;
        for x in pad..(s - pad) {
            let cx = if x < pad + r {
                pad + r
            } else if x >= s - pad - r {
                s - pad - r - 1
            } else {
                x
            };
            let cy = if y < pad + r {
                pad + r
            } else if y >= s - pad - r {
                s - pad - r - 1
            } else {
                y
            };
            let dx = (x - cx) as f32;
            let dy = (y - cy) as f32;
            if dx * dx + dy * dy <= r2 {
                img.put_pixel(x as u32, y as u32, Rgba([cr, cg, cb, 255]));
            }
        }
    }

    // Play triangle
    let cx = size as f32 * 0.54;
    let cy = size as f32 * 0.50;
    let tri_r = size as f32 * 0.22;
    let p0 = (cx - tri_r * 0.78, cy - tri_r * 0.92);
    let p1 = (cx - tri_r * 0.78, cy + tri_r * 0.92);
    let p2 = (cx + tri_r * 1.05, cy);

    let min_x = (p0.0.floor() as i32).max(0);
    let max_x = (p2.0.ceil() as i32).min(s);
    let min_y = (p0.1.floor() as i32).max(0);
    let max_y = (p1.1.ceil() as i32).min(s);

    let edge = |ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32| -> f32 {
        (px - ax) * (by - ay) - (py - ay) * (bx - ax)
    };

    for y in min_y..max_y {
        for x in min_x..max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let w0 = edge(p0.0, p0.1, p1.0, p1.1, px, py);
            let w1 = edge(p1.0, p1.1, p2.0, p2.1, px, py);
            let w2 = edge(p2.0, p2.1, p0.0, p0.1, px, py);
            if (w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0) || (w0 <= 0.0 && w1 <= 0.0 && w2 <= 0.0) {
                blend_pixel(img.get_pixel_mut(x as u32, y as u32), Rgba([255, 255, 255, 250]));
            }
        }
    }

    // Film strip ticks on left edge
    let tick_x = (size as f32 * 0.215) as i32;
    let tick_w = ((size as f32 * 0.045) as i32).max(2);
    let tick_h = ((size as f32 * 0.095) as i32).max(3);
    for offset in [-0.20f32, 0.0, 0.20] {
        let ty = (size as f32 * (0.50 + offset) - tick_h as f32 / 2.0) as i32;
        fill_rounded_rect(
            &mut img,
            tick_x,
            ty,
            tick_x + tick_w,
            ty + tick_h,
            (tick_w / 3).max(1),
            Rgba([255, 255, 255, 195]),
        );
    }
    img
}

fn write_icns_file(out_path: &Path) -> Result<(), String> {
    let specs: [(&[u8; 4], u32); 4] = [
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic09", 512),
        (b"ic10", 1024),
    ];
    let mut body: Vec<u8> = Vec::new();
    for (tag, dim) in specs {
        let rgba = render_app_icon_rgba(dim);
        let mut png_buf = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(rgba)
            .write_to(&mut png_buf, ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        let png_bytes = png_buf.into_inner();
        let chunk_len = (8 + png_bytes.len()) as u32;
        body.extend_from_slice(tag);
        body.extend_from_slice(&chunk_len.to_be_bytes());
        body.extend_from_slice(&png_bytes);
    }
    let total_len = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(total_len as usize);
    out.extend_from_slice(b"icns");
    out.extend_from_slice(&total_len.to_be_bytes());
    out.extend_from_slice(&body);
    fs::write(out_path, out).map_err(|e| e.to_string())
}

pub fn generate_tauri_icons_dir(icons_dir: &Path) -> Result<(), String> {
    fs::create_dir_all(icons_dir).map_err(|e| e.to_string())?;
    for (name, dim) in [
        ("32x32.png", 32u32),
        ("128x128.png", 128u32),
        ("128x128@2x.png", 256u32),
        ("icon.png", 512u32),
    ] {
        let img = render_app_icon_rgba(dim);
        DynamicImage::ImageRgba8(img)
            .save_with_format(icons_dir.join(name), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
    }
    let ico_img = render_app_icon_rgba(256);
    DynamicImage::ImageRgba8(ico_img)
        .save_with_format(icons_dir.join("icon.ico"), ImageFormat::Ico)
        .map_err(|e| e.to_string())?;
    write_icns_file(&icons_dir.join("icon.icns"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_imaging_helpers_render_and_verify_png_and_jpeg() {
        let tmp = tempfile::tempdir().unwrap();
        let avatar = tmp.path().join("avatar.png");
        generate_starter_avatar(&avatar, "Linh", ([242, 224, 214], [214, 179, 165], [146, 94, 78]))
            .unwrap();
        assert_eq!(verify_image_bytes(&avatar).unwrap(), (400, 400));

        let frame = tmp.path().join("frame_00.png");
        render_demo_frame(
            &frame,
            &[avatar.clone()],
            "Cảnh 1",
            "Serum Vitamin C 15%",
            "test prompt",
            "9:16",
        )
        .unwrap();
        assert_eq!(verify_image_bytes(&frame).unwrap(), (1080, 1920));

        let sheet = tmp.path().join("contact_sheet.jpg");
        build_contact_sheet(&[(0.3, frame.clone()), (1.8, frame)], &sheet).unwrap();
        let (sw, sh) = verify_image_bytes(&sheet).unwrap();
        assert!(sw > 600 && sh > 500);
    }
}
