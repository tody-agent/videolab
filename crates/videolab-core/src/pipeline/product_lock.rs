use crate::db::Database;
use crate::models::ProductLockSpec;
use crate::pipeline::agy_client::AgyClient;
use crate::pipeline::gflow_runner::GflowRunner;
use crate::pipeline::imaging::{
    create_neutral_seed_png, crop_with_safe_margin, normalize_image_to_png,
};
use crate::pipeline::ingestor::probe_video_sync;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use videolab_forensics::{pick_best_product_frames, VideoForensicsReport};

pub const MAX_CUSTOM_PRODUCT_PHOTOS: usize = 4;

fn infer_category(text: &str) -> &'static str {
    let low = text.to_lowercase();
    if ["nồi", "bếp", "hộp", "ly", "gia dụng", "kệ", "bình nước"]
        .iter()
        .any(|k| low.contains(k))
    {
        "Gia dụng"
    } else if ["áo", "váy", "quần", "túi", "giày", "thời trang", "vải"]
        .iter()
        .any(|k| low.contains(k))
    {
        "Thời trang"
    } else if ["bánh", "trà", "cà phê", "snack", "ăn"]
        .iter()
        .any(|k| low.contains(k))
    {
        "Ẩm thực"
    } else if ["tai nghe", "sạc", "điện thoại", "cáp", "chuột", "bàn phím"]
        .iter()
        .any(|k| low.contains(k))
    {
        "Công nghệ"
    } else {
        "Mỹ phẩm"
    }
}

pub fn select_candidate_timestamps(
    duration_sec: f64,
    forensics: Option<&VideoForensicsReport>,
) -> Vec<f64> {
    let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
        duration_sec
    } else {
        0.5
    };
    let upper = (dur - 0.05).max(0.0);

    if let Some(report) = forensics {
        let mut times: Vec<f64> = pick_best_product_frames(report, 3)
            .into_iter()
            .map(|c| c.timestamp_sec)
            .filter(|t| t.is_finite())
            .map(|t| (t.clamp(0.0, upper) * 1000.0).round() / 1000.0)
            .collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut deduped: Vec<f64> = Vec::new();
        for t in times {
            if deduped
                .last()
                .map(|prev| (t - *prev).abs() >= 0.05)
                .unwrap_or(true)
            {
                deduped.push(t);
            }
        }
        if !deduped.is_empty() {
            return deduped;
        }
    }

    vec![dur * 0.22, dur * 0.58]
}

fn extract_candidate_frames_sync(
    source_video: &Path,
    refs_dir: &Path,
    forensics: Option<&VideoForensicsReport>,
) -> Result<Vec<PathBuf>, String> {
    let ffmpeg = crate::config::find_tool_binary("ffmpeg", None)
        .ok_or_else(|| "ffmpeg is not installed or not on PATH".to_string())?;
    let info = probe_video_sync(source_video)?;
    let duration = info.duration_sec.max(0.5);
    let timestamps = select_candidate_timestamps(duration, forensics);

    fs::create_dir_all(refs_dir).map_err(|e| e.to_string())?;
    let mut candidates = Vec::new();
    for (idx, ts) in timestamps.iter().enumerate() {
        let out_png = refs_dir.join(format!("candidate_{:02}.png", idx + 1));
        let res = std::process::Command::new(&ffmpeg)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{ts:.3}"),
                "-i",
            ])
            .arg(source_video)
            .args(["-frames:v", "1"])
            .arg(&out_png)
            .output();
        if let Ok(out) = res {
            if out.status.success() && out_png.is_file() {
                candidates.push(out_png);
            }
        }
    }
    if candidates.is_empty() {
        return Err(format!(
            "Could not extract candidate frames from {}",
            source_video.display()
        ));
    }
    Ok(candidates)
}

fn parse_dimensions(raw: Option<&serde_json::Value>) -> HashMap<String, f64> {
    let mut out = HashMap::new();
    for (key, fallback) in [("height", 9.5), ("width", 3.2), ("depth", 3.2)] {
        let val = raw
            .and_then(|v| v.get(key))
            .and_then(|v| v.as_f64())
            .filter(|n| n.is_finite() && *n > 0.0)
            .map(|n| (n * 100.0).round() / 100.0)
            .unwrap_or(fallback);
        out.insert(key.to_string(), val);
    }
    out
}

fn parse_scale_anchors(raw: Option<&serde_json::Value>) -> serde_json::Value {
    let ratio = raw
        .and_then(|v| v.get("hand_height_ratio"))
        .and_then(|v| v.as_f64())
        .filter(|n| n.is_finite())
        .map(|n| (n.clamp(0.1, 1.2) * 100.0).round() / 100.0)
        .unwrap_or(0.55);
    let prop = raw
        .and_then(|v| v.get("prop_comparison"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Fits comfortably in an adult palm");
    serde_json::json!({
        "hand_height_ratio": ratio,
        "prop_comparison": prop,
    })
}

fn extract_tokens(note: &str) -> Vec<String> {
    static TOKEN_RE: OnceLock<Regex> = OnceLock::new();
    let re = TOKEN_RE.get_or_init(|| Regex::new(r"\b[A-Z0-9][A-Z0-9%+\-]{1,15}\b").unwrap());
    re.find_iter(note)
        .map(|m| m.as_str().to_string())
        .collect()
}

pub async fn build_product_lock(
    run_dir: &Path,
    agy: &AgyClient,
    source_video: Option<&Path>,
    custom_product_photos: Option<&[PathBuf]>,
    custom_product_note: &str,
    demo_mode: bool,
    forensics: Option<&VideoForensicsReport>,
) -> Result<ProductLockSpec, String> {
    let refs_dir = run_dir.join("product_refs");
    fs::create_dir_all(&refs_dir).map_err(|e| e.to_string())?;
    let note = custom_product_note.trim();

    if let Some(photos) = custom_product_photos.filter(|p| !p.is_empty()) {
        if photos.len() > MAX_CUSTOM_PRODUCT_PHOTOS {
            return Err(format!(
                "At most {MAX_CUSTOM_PRODUCT_PHOTOS} custom product photos are supported"
            ));
        }
        let mut norm_paths = Vec::with_capacity(photos.len());
        for (idx, src) in photos.iter().enumerate() {
            if !src.is_file() {
                return Err(format!("Custom product photo not found: {}", src.display()));
            }
            let dest = refs_dir.join(format!("custom_ref_{:02}.png", idx + 1));
            let s_clone = src.clone();
            let d_clone = dest.clone();
            tokio::task::spawn_blocking(move || normalize_image_to_png(&s_clone, &d_clone))
                .await
                .map_err(|e| e.to_string())??;
            norm_paths.push(dest);
        }

        if demo_mode {
            let product_name = if note.is_empty() {
                "Sản phẩm tải lên".to_string()
            } else {
                note.to_string()
            };
            let mut label_tokens = extract_tokens(note);
            if label_tokens.is_empty() {
                label_tokens.push(product_name.clone());
            }
            let mut dims = HashMap::new();
            dims.insert("height".to_string(), 11.0);
            dims.insert("width".to_string(), 4.2);
            dims.insert("depth".to_string(), 3.5);

            return Ok(ProductLockSpec {
                category: infer_category(&product_name).to_string(),
                product_name,
                reference_images: norm_paths
                    .iter()
                    .map(|p| p.to_string_lossy().to_string())
                    .collect(),
                reference_image_urls: None,
                exact_label_text: label_tokens,
                geometry: "Giữ nguyên đúng hình khối và tỷ lệ từ ảnh sản phẩm tải lên".to_string(),
                colors_materials: "Giữ nguyên màu sắc, chất liệu và bố cục nhãn theo ảnh tải lên".to_string(),
                estimated_dimensions_cm: dims,
                scale_anchors: serde_json::json!({
                    "hand_height_ratio": 0.6,
                    "prop_comparison": "Nằm gọn vừa phải trong lòng bàn tay người lớn"
                }),
                immutable_invariants: vec![
                    "Chỉ dùng đúng bao bì và màu sắc từ ảnh sản phẩm người dùng tải lên".to_string(),
                    "Không thêm tem giảm giá, huy hiệu chứng nhận hay logo hãng khác".to_string(),
                ],
                source_origin: "custom_upload".to_string(),
            });
        }

        let prompt = format!(
            "Inspect ONLY the attached user-uploaded ground-truth product photos.\n\
             User product note: {}\n\
             Strict grounding rules:\n\
             - Do NOT reference, guess, or copy any product name or claim from any external video.\n\
             - Transcribe exact_label_text strictly verbatim from what is visible on the packaging.\n\
             - Describe shape/geometry, colors, materials, realistic dimensions in cm, and hand scale ratio.\n\n\
             Return ONLY a single JSON object:\n\
             {{\n\
               \"category\": \"Mỹ phẩm | Gia dụng | Thời trang | Ẩm thực | Công nghệ | Khác\",\n\
               \"product_name\": \"...\",\n\
               \"exact_label_text\": [\"...\"],\n\
               \"geometry\": \"...\",\n\
               \"colors_materials\": \"...\",\n\
               \"estimated_dimensions_cm\": {{\"height\": 10.0, \"width\": 4.0, \"depth\": 4.0}},\n\
               \"scale_anchors\": {{\"hand_height_ratio\": 0.6, \"prop_comparison\": \"...\"}},\n\
               \"immutable_invariants\": [\"...\"]\n\
             }}",
            if note.is_empty() { "(none provided)" } else { note }
        );
        let media: Vec<(PathBuf, String)> = norm_paths
            .iter()
            .enumerate()
            .map(|(idx, p)| {
                (
                    p.clone(),
                    format!("Uploaded ground-truth product photo {}", idx + 1),
                )
            })
            .collect();
        let payload = agy.ask_json(&prompt, &media).await.map_err(|e| e.message)?;

        let product_name = payload
            .get("product_name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                if note.is_empty() {
                    "Sản phẩm tải lên".to_string()
                } else {
                    note.to_string()
                }
            });

        let mut labels: Vec<String> = payload
            .get("exact_label_text")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        if labels.is_empty() && !note.is_empty() {
            let toks = extract_tokens(note);
            labels = if toks.is_empty() {
                vec![note.to_string()]
            } else {
                toks
            };
        }

        let invariants: Vec<String> = payload
            .get("immutable_invariants")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_string)
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| {
                vec![
                    "Preserve exact packaging shape, colors, and front label spelling from uploaded photos"
                        .to_string(),
                ]
            });

        let category = payload
            .get("category")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| infer_category(&product_name))
            .to_string();

        return Ok(ProductLockSpec {
            category,
            product_name,
            reference_images: norm_paths
                .iter()
                .map(|p| p.to_string_lossy().to_string())
                .collect(),
            reference_image_urls: None,
            exact_label_text: labels,
            geometry: payload
                .get("geometry")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            colors_materials: payload
                .get("colors_materials")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
            estimated_dimensions_cm: parse_dimensions(payload.get("estimated_dimensions_cm")),
            scale_anchors: parse_scale_anchors(payload.get("scale_anchors")),
            immutable_invariants: invariants,
            source_origin: "custom_upload".to_string(),
        });
    }

    let src_video = source_video
        .ok_or_else(|| "Provide either custom_product_photos or source_video".to_string())?;
    if !src_video.is_file() {
        return Err(format!("Source video not found: {}", src_video.display()));
    }

    let sv_clone = src_video.to_path_buf();
    let rd_clone = refs_dir.clone();
    let forensics_owned = forensics.cloned();
    let candidates = tokio::task::spawn_blocking(move || {
        extract_candidate_frames_sync(&sv_clone, &rd_clone, forensics_owned.as_ref())
    })
    .await
    .map_err(|e| e.to_string())??;

    let crop_path = refs_dir.join("ref_front.png");
    let scale_path = refs_dir.join("ref_scale.png");

    if demo_mode {
        let c0 = candidates[0].clone();
        let c1 = candidates.get(1).cloned().unwrap_or_else(|| candidates[0].clone());
        let cp = crop_path.clone();
        let sp = scale_path.clone();
        tokio::task::spawn_blocking(move || -> Result<(), String> {
            crop_with_safe_margin(&c0, &cp, Some([0.18, 0.16, 0.82, 0.84]), 0.08)?;
            normalize_image_to_png(&c1, &sp)?;
            Ok(())
        })
        .await
        .map_err(|e| e.to_string())??;

        let mut dims = HashMap::new();
        dims.insert("height".to_string(), 9.5);
        dims.insert("width".to_string(), 3.2);
        dims.insert("depth".to_string(), 3.2);

        return Ok(ProductLockSpec {
            category: "Mỹ phẩm".to_string(),
            product_name: if note.is_empty() {
                "Serum Vitamin C 15%".to_string()
            } else {
                note.to_string()
            },
            reference_images: vec![
                crop_path.to_string_lossy().to_string(),
                scale_path.to_string_lossy().to_string(),
            ],
            reference_image_urls: None,
            exact_label_text: vec![
                "VITAMIN C".to_string(),
                "15% SERUM".to_string(),
                "30ML".to_string(),
            ],
            geometry: "Chai thủy tinh hình trụ đứng, vai bo tròn, nắp ống nhỏ giọt".to_string(),
            colors_materials: "Thân thủy tinh nâu hổ phách bán trong suốt, nắp cao su đen mờ, nhãn giấy kem chữ đen".to_string(),
            estimated_dimensions_cm: dims,
            scale_anchors: serde_json::json!({
                "hand_height_ratio": 0.55,
                "prop_comparison": "Cao khoảng 2/3 lon nước ngọt 330ml, nằm gọn trong lòng bàn tay"
            }),
            immutable_invariants: vec![
                "Giữ nguyên chính tả và bố cục nhãn mặt trước".to_string(),
                "Không đổi màu thân chai nâu hổ phách sang trong suốt".to_string(),
                "Không tự thêm tem giảm giá hay huy hiệu chứng nhận".to_string(),
            ],
            source_origin: "source_video".to_string(),
        });
    }

    let max_idx = candidates.len().saturating_sub(1);
    let prompt = format!(
        "Inspect the {} attached candidate video frames and identify the clearest product view.\n\
         Estimate a tight bounding box [x1, y1, x2, y2] (normalized 0.0 to 1.0) around the hero product in the best frame (best_frame_index is 0 to {max_idx}).\n\
         Transcribe exact_label_text verbatim from the packaging only; do not invent claims.\n\n\
         Return ONLY a single JSON object:\n\
         {{\n\
           \"best_frame_index\": 0,\n\
           \"bbox\": [0.2, 0.2, 0.8, 0.85],\n\
           \"category\": \"Mỹ phẩm | Gia dụng | Thời trang | Ẩm thực | Công nghệ | Khác\",\n\
           \"product_name\": \"...\",\n\
           \"exact_label_text\": [\"...\"],\n\
           \"geometry\": \"...\",\n\
           \"colors_materials\": \"...\",\n\
           \"estimated_dimensions_cm\": {{\"height\": 9.5, \"width\": 3.2, \"depth\": 3.2}},\n\
           \"scale_anchors\": {{\"hand_height_ratio\": 0.55, \"prop_comparison\": \"...\"}},\n\
           \"immutable_invariants\": [\"...\"]\n\
         }}",
        candidates.len()
    );
    let media: Vec<(PathBuf, String)> = candidates
        .iter()
        .enumerate()
        .map(|(i, p)| (p.clone(), format!("Candidate frame {}", i + 1)))
        .collect();
    let payload = agy.ask_json(&prompt, &media).await.map_err(|e| e.message)?;

    let best_idx = payload
        .get("best_frame_index")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).min(max_idx))
        .unwrap_or(0);
    let other_idx = if candidates.len() > 1 {
        if best_idx == 0 {
            1
        } else {
            0
        }
    } else {
        best_idx
    };

    let bbox: Option<[f64; 4]> = payload
        .get("bbox")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            if arr.len() == 4 {
                Some([
                    arr[0].as_f64()?,
                    arr[1].as_f64()?,
                    arr[2].as_f64()?,
                    arr[3].as_f64()?,
                ])
            } else {
                None
            }
        });

    let c_best = candidates[best_idx].clone();
    let c_other = candidates[other_idx].clone();
    let cp = crop_path.clone();
    let sp = scale_path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        crop_with_safe_margin(&c_best, &cp, bbox, 0.12)?;
        normalize_image_to_png(&c_other, &sp)?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;

    let product_name = payload
        .get("product_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            if note.is_empty() {
                "Sản phẩm tham khảo".to_string()
            } else {
                note.to_string()
            }
        });

    let labels: Vec<String> = payload
        .get("exact_label_text")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let invariants: Vec<String> = payload
        .get("immutable_invariants")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::trim).filter(|s| !s.is_empty()))
                .map(str::to_string)
                .collect()
        })
        .filter(|v: &Vec<String>| !v.is_empty())
        .unwrap_or_else(|| {
            vec!["Preserve exact packaging shape, colors, and front label spelling".to_string()]
        });

    let category = payload
        .get("category")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| infer_category(&product_name))
        .to_string();

    Ok(ProductLockSpec {
        category,
        product_name,
        reference_images: vec![
            crop_path.to_string_lossy().to_string(),
            scale_path.to_string_lossy().to_string(),
        ],
        reference_image_urls: None,
        exact_label_text: labels,
        geometry: payload
            .get("geometry")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        colors_materials: payload
            .get("colors_materials")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string(),
        estimated_dimensions_cm: parse_dimensions(payload.get("estimated_dimensions_cm")),
        scale_anchors: parse_scale_anchors(payload.get("scale_anchors")),
        immutable_invariants: invariants,
        source_origin: "source_video".to_string(),
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn resolve_character_refs(
    mode: &str,
    char_dir: &Path,
    db: &Database,
    gflow: &GflowRunner,
    project_id: &str,
    profile: &str,
    persona_hint: &str,
    character_id: Option<&str>,
) -> Result<(Vec<PathBuf>, String), String> {
    let norm_mode = if mode.trim().is_empty() {
        "auto_pov"
    } else {
        mode.trim()
    };

    if norm_mode == "auto_pov" {
        return Ok((Vec::new(), "hands-only POV, no human face visible".to_string()));
    }

    if norm_mode == "auto_synth" {
        fs::create_dir_all(char_dir).map_err(|e| e.to_string())?;
        let synth_path = char_dir.join("synth_char.png");
        let persona_desc = if persona_hint.trim().is_empty() {
            "Young Vietnamese UGC reviewer, natural soft daylight, warm minimal style".to_string()
        } else {
            persona_hint.trim().to_string()
        };
        if synth_path.is_file()
            && fs::metadata(&synth_path)
                .map(|m| m.len() > 0)
                .unwrap_or(false)
        {
            return Ok((vec![synth_path], persona_desc));
        }
        let seed_path = char_dir.join("char_seed.png");
        let sp_clone = seed_path.clone();
        tokio::task::spawn_blocking(move || create_neutral_seed_png(&sp_clone))
            .await
            .map_err(|e| e.to_string())??;

        let synth_prompt = format!(
            "Neutral studio portrait reference of a fictional adult creator for consistent UGC product reviews. \
             Persona: {persona_desc}. Natural skin texture, relaxed gentle smile, soft window daylight, \
             clean cream background, 9:16 vertical framing, no text, no watermark."
        );
        let short_name: String = persona_desc.chars().take(28).collect();
        let out = gflow
            .generate_image_i2i(
                &synth_prompt,
                &[seed_path],
                &synth_path,
                project_id,
                profile,
                "nano3",
                "9:16",
                "CHAR",
                &short_name,
            )
            .await
            .map_err(|e| e.message)?;
        return Ok((vec![out], persona_desc));
    }

    let lookup_id = if norm_mode == "saved" {
        character_id.unwrap_or("")
    } else {
        norm_mode
    };
    let character = db
        .get_character(lookup_id)?
        .ok_or_else(|| format!("Saved character not found: {lookup_id}"))?;

    let mut refs = Vec::new();
    if !character.face_path.trim().is_empty() {
        let p = PathBuf::from(&character.face_path);
        if p.is_file() {
            refs.push(p);
        }
    }
    if let Some(ref bp) = character.body_path {
        if !bp.trim().is_empty() {
            let p = PathBuf::from(bp);
            if p.is_file() {
                refs.push(p);
            }
        }
    }
    if refs.is_empty() {
        return Err(format!(
            "Saved character '{}' has no accessible local reference images",
            character.name
        ));
    }
    let notes = if character.notes.trim().is_empty() {
        format!("Creator {}", character.name)
    } else {
        character.notes.trim().to_string()
    };
    Ok((refs, notes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use videolab_forensics::{
        CameraMotionKind, CameraTrajectory, ForensicShot, MotionRegime, ProductionGuess,
        ProductionKind, SpatialMetrics, TransitionKind, VideoForensicsReport,
    };

    fn make_shot(idx: usize, start: f64, end: f64, peak: f64, sharpness: f64) -> ForensicShot {
        ForensicShot {
            shot_index: idx,
            start_sec: start,
            end_sec: end,
            duration_sec: (end - start).max(0.0),
            transition_in: if idx == 0 {
                TransitionKind::Start
            } else {
                TransitionKind::HardCut
            },
            camera: CameraTrajectory {
                kind: CameraMotionKind::Static,
                net_zoom_pct: 0.0,
                pan_x_pct: 0.0,
                pan_y_pct: 0.0,
                stability_score: 0.95,
            },
            motion_regime: MotionRegime::AnchoredPose,
            dup_frame_ratio: 0.1,
            spatial: SpatialMetrics {
                sharpness,
                noise_sigma: 1.5,
                flat_ratio: 0.2,
                palette95: 64,
                saturation: 0.4,
                safe_zone_clean_score: 0.9,
            },
            has_speech: true,
            rms_dbfs: Some(-18.0),
            peak_frame_sec: peak,
            spoken_text: None,
        }
    }

    fn make_report(duration_sec: f64, shots: Vec<ForensicShot>) -> VideoForensicsReport {
        VideoForensicsReport {
            schema_version: 1,
            duration_sec,
            width: 1080,
            height: 1920,
            fps: 30.0,
            has_audio: true,
            truncated: false,
            avg_shot_sec: if shots.is_empty() {
                0.0
            } else {
                duration_sec / shots.len() as f64
            },
            shots,
            transition_counts: HashMap::new(),
            production_guess: ProductionGuess {
                kind: ProductionKind::LiveAction,
                confidence: 0.8,
                evidence_vi: Vec::new(),
            },
            audio: None,
            candidate_frames: Vec::new(),
            analysis_ms: 42,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn test_product_lock_prefers_forensics_candidate_frames_over_hardcoded_ratios() {
        let duration = 10.0;
        // Fallback when forensics is None.
        assert_eq!(select_candidate_timestamps(duration, None), vec![2.2, 5.8]);

        // Fallback when forensics has no shots/candidates.
        let empty_report = make_report(duration, Vec::new());
        assert_eq!(
            select_candidate_timestamps(duration, Some(&empty_report)),
            vec![2.2, 5.8]
        );

        // Prefers top 3 pick_best_product_frames peaks, sorted, deduped, clamped to [0.0, duration - 0.05].
        let report = make_report(
            duration,
            vec![
                make_shot(0, 0.0, 2.5, 10.4, 220.0), // clamped to 9.95
                make_shot(1, 2.5, 5.0, 3.1, 180.0),
                make_shot(2, 5.0, 7.5, 1.0, 50.0), // dropped (lowest sharpness)
                make_shot(3, 7.5, 10.0, 0.8, 300.0),
            ],
        );
        let picked = select_candidate_timestamps(duration, Some(&report));
        assert_eq!(picked, vec![0.8, 3.1, 9.95]);

        // Deduplicates candidates whose clamped timestamps collide.
        let dup_report = make_report(
            duration,
            vec![
                make_shot(0, 0.0, 3.0, 10.1, 220.0), // clamped 9.95
                make_shot(1, 3.0, 6.0, 10.2, 210.0), // clamped 9.95 (deduped)
                make_shot(2, 6.0, 10.0, -1.0, 200.0), // fallback midpoint 8.0 in pick_best_product_frames
            ],
        );
        let dup_picked = select_candidate_timestamps(duration, Some(&dup_report));
        assert_eq!(dup_picked, vec![8.0, 9.95]);
    }
}

