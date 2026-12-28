from __future__ import annotations

import json
import sqlite3
import threading
import uuid
from pathlib import Path
from typing import Any

from PIL import Image, ImageDraw, ImageFont

from backend.models import (
    AppSettings,
    CharacterProfile,
    CreateRunRequest,
    LessonCard,
    NarrativeBeat,
    ProductLockSpec,
    QaFixRule,
    QaStage1Result,
    QaStage2Result,
    RunRecord,
    ShotSpec,
    TrendFormula,
    utc_now_iso,
)

INTERRUPTED_STATUSES = ("queued", "running", "needs_frame_fix", "paused_step3")

_RUN_JSON_FIELDS = {
    "custom_product_photos": "custom_product_photos_json",
    "product_lock": "product_lock_json",
    "lessons": "lessons_json",
    "narrative_beats": "narrative_beats_json",
    "qa2_result": "qa2_result_json",
}

_RUN_BOOL_FIELDS = {"pause_at_step3", "exported"}

_RUN_SCALAR_FIELDS = {
    "source_url",
    "source_video_path",
    "source_duration_sec",
    "source_language",
    "contact_sheet_path",
    "pinned_formula_id",
    "learned_formula_id",
    "character_mode",
    "character_id",
    "custom_product_note",
    "extra_note",
    "profile_name",
    "flow_project_id",
    "status",
    "step",
    "run_mode",
    "video_model",
    "output_mp4",
    "output_srt",
    "output_ass",
    "qa_status",
    "progress_message",
    "win_score_awarded",
    "error",
    "updated_at",
}

_SHOT_SCALAR_FIELDS = {
    "duration_sec",
    "estimated_duration_sec",
    "beat_role",
    "camera_angle",
    "script_vi",
    "background_vi",
    "image_prompt_en",
    "motion_prompt_en",
    "resolution",
    "frame_path",
    "clip_path",
    "tts_path",
    "qa1_retries",
    "qa2_status",
    "qa2_retries",
    "status",
}

_STARTER_CHARACTERS: tuple[dict[str, Any], ...] = (
    {
        "id": "char_linh",
        "name": "Linh",
        "filename": "linh_face.png",
        "voice_id": "vi-VN-HoaiMyNeural",
        "notes": "Phong cách review mỹ phẩm gần gũi, ánh sáng tự nhiên, nói rõ chữ.",
        "palette": ((242, 224, 214), (214, 179, 165), (146, 94, 78)),
    },
    {
        "id": "char_nora",
        "name": "Nora",
        "filename": "nora_face.png",
        "voice_id": "vi-VN-HoaiMyNeural",
        "notes": "Phong cách gia dụng tối giản Japandi, giọng ấm áp đáng tin cậy.",
        "palette": ((219, 228, 222), (171, 191, 180), (74, 102, 88)),
    },
    {
        "id": "char_zuri",
        "name": "Zuri",
        "filename": "zuri_face.png",
        "voice_id": "vi-VN-HoaiMyNeural",
        "notes": "Phong cách thời trang năng động, góc quay trẻ trung bắt nhịp nhanh.",
        "palette": ((222, 226, 238), (174, 185, 214), (78, 92, 134)),
    },
)


def _json_dumps(value: Any) -> str:
    if hasattr(value, "model_dump"):
        value = value.model_dump()
    elif isinstance(value, list):
        value = [item.model_dump() if hasattr(item, "model_dump") else item for item in value]
    return json.dumps(value, ensure_ascii=False)


def _generate_starter_avatar(
    target_path: Path,
    name: str,
    palette: tuple[tuple[int, int, int], tuple[int, int, int], tuple[int, int, int]],
) -> None:
    """Render a crisp 400x400 Cupertino-style minimal avatar PNG via Pillow."""
    if target_path.exists():
        return
    target_path.parent.mkdir(parents=True, exist_ok=True)
    top_rgb, bottom_rgb, accent_rgb = palette
    size = 800
    img = Image.new("RGB", (size, size), top_rgb)
    draw = ImageDraw.Draw(img)

    # Smooth vertical gradient backdrop
    for y in range(size):
        t = y / (size - 1)
        r = int(top_rgb[0] * (1 - t) + bottom_rgb[0] * t)
        g = int(top_rgb[1] * (1 - t) + bottom_rgb[1] * t)
        b = int(top_rgb[2] * (1 - t) + bottom_rgb[2] * t)
        draw.line([(0, y), (size, y)], fill=(r, g, b))

    # Minimalist translucent halo & portrait silhouette
    overlay = Image.new("RGBA", (size, size), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    od.ellipse((110, 90, 690, 670), fill=(255, 255, 255, 115))
    od.ellipse((275, 195, 525, 445), fill=(*accent_rgb, 215))
    od.pieslice((165, 465, 635, 920), start=180, end=360, fill=(*accent_rgb, 215))

    # Clean initial badge in bottom-right corner
    badge_box = (552, 552, 728, 728)
    od.ellipse(badge_box, fill=(255, 255, 255, 238))
    od.ellipse(badge_box, outline=(*accent_rgb, 90), width=6)

    font: ImageFont.ImageFont | ImageFont.FreeTypeFont
    font_candidates = (
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
    )
    font = ImageFont.load_default()
    for font_path in font_candidates:
        if Path(font_path).is_file():
            font = ImageFont.truetype(font_path, 92)
            break

    initial = name[:1].upper()
    bbox = od.textbbox((0, 0), initial, font=font)
    tw = bbox[2] - bbox[0]
    th = bbox[3] - bbox[1]
    tx = 640 - tw / 2 - bbox[0]
    ty = 640 - th / 2 - bbox[1]
    od.text((tx, ty), initial, fill=(*accent_rgb, 255), font=font)

    composed = Image.alpha_composite(img.convert("RGBA"), overlay).convert("RGB")
    final_img = composed.resize((400, 400), Image.Resampling.LANCZOS)
    final_img.save(target_path, format="PNG")


def _starter_formulas() -> list[TrendFormula]:
    return [
        TrendFormula(
            id="frm_seed_beauty",
            source_url="seed://videolab/my-pham-serum-hook-3s",
            category="Mỹ phẩm",
            title="Cận cảnh kết cấu + câu hỏi ngắn 3 giây",
            hook_pattern="Mở đầu tay cầm chai đối diện ống kính, hỏi đúng 1 vấn đề da phổ biến",
            pacing_sec_per_cut=3.8,
            beat_map=[
                NarrativeBeat(
                    window_label="0–3s",
                    start_sec=0.0,
                    end_sec=3.0,
                    role="Hook",
                    summary_vi="Cận cảnh sản phẩm trong tay dưới ánh nắng sớm, mở câu hỏi ngắn.",
                    camera_note="POV cận, nền bàn sáng gọn",
                ),
                NarrativeBeat(
                    window_label="3–8s",
                    start_sec=3.0,
                    end_sec=8.0,
                    role="Texture",
                    summary_vi="Quay giọt kết cấu trên mu bàn tay, nhấn cảm giác thấm nhẹ tự nhiên.",
                    camera_note="Macro 45 độ, chuyển động chậm",
                ),
                NarrativeBeat(
                    window_label="8–14s",
                    start_sec=8.0,
                    end_sec=14.0,
                    role="Label",
                    summary_vi="Giữ thẳng nhãn mặt trước rõ chữ để người xem kiểm chứng thông tin.",
                    camera_note="Chính diện ổn định",
                ),
                NarrativeBeat(
                    window_label="14–19s",
                    start_sec=14.0,
                    end_sec=19.0,
                    role="CTA",
                    summary_vi="Gợi ý xem chi tiết thành phần và lựa chọn dung tích trong giỏ hàng.",
                    camera_note="Đặt cạnh vật chuẩn tỷ lệ",
                ),
            ],
            lessons=[
                LessonCard(
                    title="Hook trực diện không vòng vo",
                    category="Hook",
                    insight_vi="Đưa sản phẩm rõ nét ngay khung hình đầu giúp giảm lướt qua trong 2 giây.",
                    takeaway_vi="Mở cảnh 1 bằng tay cầm chính diện và 1 câu ngắn dưới 10 chữ.",
                ),
                LessonCard(
                    title="Nhịp cắt đều 3.5–4.5 giây",
                    category="Nhịp cắt",
                    insight_vi="Mỗi cảnh đổi một góc quay khác nhau giữ cảm giác tự nhiên kiểu UGC.",
                    takeaway_vi="Xen kẽ góc cận nhãn và góc thử kết cấu trên mu bàn tay.",
                ),
                LessonCard(
                    title="Tỷ lệ bàn tay tạo độ tin cậy",
                    category="Khung hình",
                    insight_vi="Người xem hình dung đúng kích thước thật khi sản phẩm nằm gọn trong lòng bàn tay.",
                    takeaway_vi="Luôn giữ tỷ lệ sản phẩm nhất quán giữa các cảnh.",
                ),
                LessonCard(
                    title="CTA an toàn chính sách",
                    category="CTA an toàn",
                    insight_vi="Chia sẻ trải nghiệm cá nhân mềm mại thay vì cam kết tuyệt đối.",
                    takeaway_vi="Mời người xem tự đối chiếu nhãn và bấm giỏ hàng tham khảo.",
                ),
            ],
            why_it_works=(
                "Kết hợp góc tay cầm chân thực, nhịp cắt gọn và lời thoại chia sẻ trải nghiệm "
                "tự nhiên nên giữ chân tốt mà vẫn an toàn chính sách TikTok Shop."
            ),
            source_language="vi",
            duration_sec=19.0,
            win_score=4,
            usage_count=3,
            qa_pass_first_try_count=2,
        ),
        TrendFormula(
            id="frm_seed_home",
            source_url="seed://videolab/gia-dung-truoc-sau",
            category="Gia dụng",
            title="Sắp xếp góc bếp trước/sau 4 nhịp gọn",
            hook_pattern="Cho thấy sự bừa bộn nhẹ ở giây đầu rồi chuyển thẳng sang thao tác gọn gàng",
            pacing_sec_per_cut=4.2,
            beat_map=[
                NarrativeBeat(
                    window_label="0–3s",
                    start_sec=0.0,
                    end_sec=3.0,
                    role="Hook",
                    summary_vi="Cảnh góc bàn bừa nhẹ và câu mở gợi sự đồng cảm.",
                    camera_note="Trung cảnh cố định",
                ),
                NarrativeBeat(
                    window_label="3–9s",
                    start_sec=3.0,
                    end_sec=9.0,
                    role="Action",
                    summary_vi="Đặt sản phẩm vào đúng vị trí sử dụng, quay thao tác 1 tay rõ ràng.",
                    camera_note="Cận thao tác tay",
                ),
                NarrativeBeat(
                    window_label="9–15s",
                    start_sec=9.0,
                    end_sec=15.0,
                    role="Detail",
                    summary_vi="Soi chất liệu bề mặt, đường hoàn thiện và kích thước cạnh vật quen thuộc.",
                    camera_note="Lia nhẹ ngang mặt bàn",
                ),
                NarrativeBeat(
                    window_label="15–20s",
                    start_sec=15.0,
                    end_sec=20.0,
                    role="CTA",
                    summary_vi="Toàn cảnh góc bếp ngăn nắp sau khi sắp xếp, nhắc xem kích thước ở giỏ.",
                    camera_note="Toàn cảnh thoáng vùng đáy",
                ),
            ],
            lessons=[
                LessonCard(
                    title="Chuyển trạng thái dễ hiểu ngay",
                    category="Hook",
                    insight_vi="Sự tương phản trước/sau trực quan kể chuyện nhanh hơn lời quảng cáo.",
                    takeaway_vi="Giữ cùng 1 góc máy giữa cảnh mở và cảnh hoàn thiện.",
                ),
                LessonCard(
                    title="Chứng minh kích thước thật",
                    category="Khung hình",
                    insight_vi="Đồ gia dụng dễ gây hiểu nhầm kích cỡ nếu chụp cô lập trên nền trắng.",
                    takeaway_vi="Luôn đặt cạnh ly nước, kệ bếp hoặc bàn tay để neo tỷ lệ.",
                ),
                LessonCard(
                    title="Nhấn thao tác 1 tay",
                    category="Nhịp cắt",
                    insight_vi="Thao tác mở nắp, gài khóa gọn gàng giúp người xem thấy tiện ngay.",
                    takeaway_vi="Dành hẳn cảnh 2 cho đúng 1 chuyển động đơn giản.",
                ),
                LessonCard(
                    title="Không thổi phồng công dụng",
                    category="CTA an toàn",
                    insight_vi="Nêu đúng công năng nhìn thấy và vật liệu trên bao bì.",
                    takeaway_vi="Nhắc người xem đo lại kích thước góc bếp trước khi chọn.",
                ),
            ],
            why_it_works=(
                "Tối giản câu chữ, tập trung vào tương phản không gian và thao tác thực tế "
                "nên phù hợp với video gia dụng không cần lộ mặt."
            ),
            source_language="vi",
            duration_sec=20.0,
            win_score=3,
            usage_count=2,
            qa_pass_first_try_count=2,
        ),
        TrendFormula(
            id="frm_seed_fashion",
            source_url="seed://videolab/thoi-trang-phoi-do-3-goc",
            category="Thời trang",
            title="Cận chất vải + form dáng 3 góc chuyển nhanh",
            hook_pattern="Kéo nhẹ chất vải dưới ánh sáng tự nhiên trước khi chuyển sang tổng thể form",
            pacing_sec_per_cut=3.5,
            beat_map=[
                NarrativeBeat(
                    window_label="0–3s",
                    start_sec=0.0,
                    end_sec=3.0,
                    role="Hook",
                    summary_vi="Cận bề mặt vải và đường may rõ nét dưới ánh sáng cửa sổ.",
                    camera_note="Macro chuyển nhẹ",
                ),
                NarrativeBeat(
                    window_label="3–8s",
                    start_sec=3.0,
                    end_sec=8.0,
                    role="Detail",
                    summary_vi="Đặt phụ kiện/trang phục trên nền trung tính để giữ nguyên tông màu thật.",
                    camera_note="Top-down phẳng",
                ),
                NarrativeBeat(
                    window_label="8–14s",
                    start_sec=8.0,
                    end_sec=14.0,
                    role="Fit",
                    summary_vi="Chuyển sang góc phối sẵn 1 bộ đơn giản dễ ứng dụng hàng ngày.",
                    camera_note="Trung cảnh 9:16 sạch nền",
                ),
                NarrativeBeat(
                    window_label="14–18s",
                    start_sec=14.0,
                    end_sec=18.0,
                    role="CTA",
                    summary_vi="Gợi ý xem bảng màu và số đo chi tiết ngay bên dưới giỏ hàng.",
                    camera_note="Tĩnh, chừa vùng phụ đề",
                ),
            ],
            lessons=[
                LessonCard(
                    title="Chân thực màu sắc dưới nắng nhẹ",
                    category="Khung hình",
                    insight_vi="Tông màu chuẩn giúp giảm tỷ lệ hoàn hàng do khác ảnh mô tả.",
                    takeaway_vi="Ưu tiên ánh sáng tự nhiên ban ngày, tránh filter đổi màu.",
                ),
                LessonCard(
                    title="Soi chất liệu ngay 3 giây đầu",
                    category="Hook",
                    insight_vi="Khách mua thời trang quan tâm độ đứng form và độ dày vải đầu tiên.",
                    takeaway_vi="Mở bằng cận bề mặt vải hoặc chi tiết khuy/đường may.",
                ),
                LessonCard(
                    title="Gợi ý phối đồ thực tế",
                    category="Nhịp cắt",
                    insight_vi="Cho thấy cách mặc cùng đồ cơ bản tăng động lực thêm vào giỏ.",
                    takeaway_vi="Giữ bảng màu nền tối giản để nổi bật sản phẩm.",
                ),
                LessonCard(
                    title="Nhắc đối chiếu số đo",
                    category="CTA an toàn",
                    insight_vi="Lời khuyên xem bảng size tạo cảm giác tư vấn trung thực.",
                    takeaway_vi="Không cam kết hợp mọi dáng người hay mặc bao gầy.",
                ),
            ],
            why_it_works=(
                "Cân bằng giữa nhịp chuyển góc nhanh và độ trung thực về màu sắc/chất liệu "
                "giúp tăng tỷ lệ xem hết video và hạn chế rủi ro khiếu nại sản phẩm."
            ),
            source_language="vi",
            duration_sec=18.0,
            win_score=2,
            usage_count=1,
            qa_pass_first_try_count=1,
        ),
    ]


class Database:
    """Thread-safe SQLite store for runs, shots, characters, trend formulas, and QA rules."""

    def __init__(
        self,
        db_path: Path,
        characters_dir: Path | None = None,
        seed_defaults: bool = True,
    ) -> None:
        self.db_path = Path(db_path)
        self.characters_dir = Path(characters_dir) if characters_dir is not None else None
        self.db_path.parent.mkdir(parents=True, exist_ok=True)
        self._lock = threading.RLock()
        self._conn = sqlite3.connect(
            str(self.db_path),
            timeout=15.0,
            check_same_thread=False,
        )
        self._conn.row_factory = sqlite3.Row
        self._init_schema()
        if seed_defaults:
            self._seed_defaults()

    def close(self) -> None:
        with self._lock:
            self._conn.close()

    def __enter__(self) -> Database:
        return self

    def __exit__(self, exc_type: Any, exc: Any, tb: Any) -> None:
        self.close()

    def _init_schema(self) -> None:
        with self._lock:
            self._conn.execute("PRAGMA journal_mode = WAL;")
            self._conn.execute("PRAGMA foreign_keys = ON;")
            self._conn.executescript(
                """
                CREATE TABLE IF NOT EXISTS runs (
                    id TEXT PRIMARY KEY,
                    source_url TEXT NOT NULL DEFAULT '',
                    source_video_path TEXT,
                    source_duration_sec REAL NOT NULL DEFAULT 0.0,
                    source_language TEXT NOT NULL DEFAULT '',
                    contact_sheet_path TEXT,
                    pinned_formula_id TEXT,
                    learned_formula_id TEXT,
                    character_mode TEXT NOT NULL DEFAULT 'auto_pov',
                    character_id TEXT,
                    custom_product_photos_json TEXT NOT NULL DEFAULT '[]',
                    custom_product_note TEXT NOT NULL DEFAULT '',
                    extra_note TEXT NOT NULL DEFAULT '',
                    profile_name TEXT NOT NULL DEFAULT 'default',
                    flow_project_id TEXT,
                    status TEXT NOT NULL DEFAULT 'queued',
                    step INTEGER NOT NULL DEFAULT 1,
                    pause_at_step3 INTEGER NOT NULL DEFAULT 0,
                    run_mode TEXT NOT NULL DEFAULT 'auto',
                    video_model TEXT NOT NULL DEFAULT 'omni-1.2',
                    output_mp4 TEXT,
                    output_srt TEXT,
                    output_ass TEXT,
                    product_lock_json TEXT,
                    lessons_json TEXT NOT NULL DEFAULT '[]',
                    narrative_beats_json TEXT NOT NULL DEFAULT '[]',
                    qa_status TEXT NOT NULL DEFAULT 'pending',
                    qa2_result_json TEXT,
                    progress_message TEXT NOT NULL DEFAULT '',
                    exported INTEGER NOT NULL DEFAULT 0,
                    win_score_awarded INTEGER NOT NULL DEFAULT 0,
                    error TEXT,
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS shots (
                    id TEXT PRIMARY KEY,
                    run_id TEXT NOT NULL,
                    shot_index INTEGER NOT NULL,
                    duration_sec REAL NOT NULL DEFAULT 4.0,
                    estimated_duration_sec REAL NOT NULL DEFAULT 4.0,
                    beat_role TEXT NOT NULL DEFAULT '',
                    camera_angle TEXT NOT NULL DEFAULT '',
                    label_visible INTEGER NOT NULL DEFAULT 1,
                    script_vi TEXT NOT NULL DEFAULT '',
                    background_vi TEXT NOT NULL DEFAULT '',
                    image_prompt_en TEXT NOT NULL DEFAULT '',
                    motion_prompt_en TEXT NOT NULL DEFAULT '',
                    resolution TEXT NOT NULL DEFAULT '2K',
                    frame_path TEXT,
                    clip_path TEXT,
                    tts_path TEXT,
                    qa1_json TEXT,
                    qa1_retries INTEGER NOT NULL DEFAULT 0,
                    qa2_status TEXT NOT NULL DEFAULT 'pending',
                    qa2_retries INTEGER NOT NULL DEFAULT 0,
                    status TEXT NOT NULL DEFAULT 'pending',
                    UNIQUE(run_id, shot_index),
                    FOREIGN KEY (run_id) REFERENCES runs(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS characters (
                    id TEXT PRIMARY KEY,
                    name TEXT NOT NULL,
                    face_path TEXT NOT NULL DEFAULT '',
                    body_path TEXT,
                    voice_id TEXT NOT NULL DEFAULT 'vi-VN-HoaiMyNeural',
                    notes TEXT NOT NULL DEFAULT '',
                    source TEXT NOT NULL DEFAULT 'local',
                    created_at TEXT NOT NULL
                );

                CREATE TABLE IF NOT EXISTS trend_formulas (
                    id TEXT PRIMARY KEY,
                    source_url TEXT NOT NULL DEFAULT '',
                    category TEXT NOT NULL DEFAULT 'Khác',
                    title TEXT NOT NULL DEFAULT '',
                    hook_pattern TEXT NOT NULL DEFAULT '',
                    pacing_sec_per_cut REAL NOT NULL DEFAULT 4.0,
                    beat_map_json TEXT NOT NULL DEFAULT '[]',
                    lessons_json TEXT NOT NULL DEFAULT '[]',
                    why_it_works TEXT NOT NULL DEFAULT '',
                    source_language TEXT NOT NULL DEFAULT 'vi',
                    duration_sec REAL NOT NULL DEFAULT 0.0,
                    win_score INTEGER NOT NULL DEFAULT 0,
                    usage_count INTEGER NOT NULL DEFAULT 0,
                    qa_pass_first_try_count INTEGER NOT NULL DEFAULT 0,
                    created_at TEXT NOT NULL
                );

                CREATE UNIQUE INDEX IF NOT EXISTS idx_trend_formulas_source_url
                    ON trend_formulas(source_url)
                    WHERE source_url != '';

                CREATE TABLE IF NOT EXISTS qa_fix_rules (
                    id TEXT PRIMARY KEY,
                    category TEXT NOT NULL DEFAULT 'Mỹ phẩm',
                    failure_type TEXT NOT NULL DEFAULT '',
                    rule_en TEXT NOT NULL,
                    rule_en_norm TEXT NOT NULL,
                    source_note TEXT NOT NULL DEFAULT '',
                    enabled INTEGER NOT NULL DEFAULT 1,
                    hit_count INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL,
                    UNIQUE(category, failure_type, rule_en_norm)
                );

                CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY,
                    value_json TEXT NOT NULL
                );
                """
            )
            self._conn.commit()

    def _seed_defaults(self) -> None:
        with self._lock:
            char_count = self._conn.execute("SELECT COUNT(*) FROM characters").fetchone()[0]
            if char_count == 0:
                if self.characters_dir is not None:
                    self.characters_dir.mkdir(parents=True, exist_ok=True)
                for spec in _STARTER_CHARACTERS:
                    face_path = ""
                    if self.characters_dir is not None:
                        avatar_path = self.characters_dir / spec["filename"]
                        _generate_starter_avatar(avatar_path, spec["name"], spec["palette"])
                        face_path = str(avatar_path.resolve())
                    profile = CharacterProfile(
                        id=spec["id"],
                        name=spec["name"],
                        face_path=face_path,
                        voice_id=spec["voice_id"],
                        notes=spec["notes"],
                        source="starter",
                    )
                    self._conn.execute(
                        """
                        INSERT INTO characters (id, name, face_path, body_path, voice_id, notes, source, created_at)
                        VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                        """,
                        (
                            profile.id,
                            profile.name,
                            profile.face_path,
                            profile.body_path,
                            profile.voice_id,
                            profile.notes,
                            profile.source,
                            profile.created_at,
                        ),
                    )
                self._conn.commit()

            formula_count = self._conn.execute("SELECT COUNT(*) FROM trend_formulas").fetchone()[0]
            if formula_count == 0:
                for formula in _starter_formulas():
                    self._insert_trend_formula(formula)
                self._conn.commit()

    # ------------------------------------------------------------------
    # Row converters
    # ------------------------------------------------------------------

    @staticmethod
    def _row_to_run(row: sqlite3.Row) -> RunRecord:
        product_lock_raw = json.loads(row["product_lock_json"]) if row["product_lock_json"] else None
        qa2_raw = json.loads(row["qa2_result_json"]) if row["qa2_result_json"] else None
        return RunRecord(
            id=row["id"],
            source_url=row["source_url"],
            source_video_path=row["source_video_path"],
            source_duration_sec=row["source_duration_sec"],
            source_language=row["source_language"],
            contact_sheet_path=row["contact_sheet_path"],
            pinned_formula_id=row["pinned_formula_id"],
            learned_formula_id=row["learned_formula_id"],
            character_mode=row["character_mode"],
            character_id=row["character_id"],
            custom_product_photos=json.loads(row["custom_product_photos_json"]),
            custom_product_note=row["custom_product_note"],
            extra_note=row["extra_note"],
            profile_name=row["profile_name"],
            flow_project_id=row["flow_project_id"],
            status=row["status"],
            step=row["step"],
            pause_at_step3=bool(row["pause_at_step3"]),
            run_mode=row["run_mode"],
            video_model=row["video_model"],
            output_mp4=row["output_mp4"],
            output_srt=row["output_srt"],
            output_ass=row["output_ass"],
            product_lock=ProductLockSpec.model_validate(product_lock_raw) if product_lock_raw else None,
            lessons=[LessonCard.model_validate(item) for item in json.loads(row["lessons_json"])],
            narrative_beats=[
                NarrativeBeat.model_validate(item) for item in json.loads(row["narrative_beats_json"])
            ],
            qa_status=row["qa_status"],
            qa2_result=QaStage2Result.model_validate(qa2_raw) if qa2_raw else None,
            progress_message=row["progress_message"],
            exported=bool(row["exported"]),
            win_score_awarded=row["win_score_awarded"],
            error=row["error"],
            created_at=row["created_at"],
            updated_at=row["updated_at"],
        )

    @staticmethod
    def _row_to_shot(row: sqlite3.Row) -> ShotSpec:
        qa1_raw = json.loads(row["qa1_json"]) if row["qa1_json"] else None
        return ShotSpec(
            id=row["id"],
            run_id=row["run_id"],
            shot_index=row["shot_index"],
            duration_sec=row["duration_sec"],
            estimated_duration_sec=row["estimated_duration_sec"],
            beat_role=row["beat_role"],
            camera_angle=row["camera_angle"],
            label_visible=bool(row["label_visible"]),
            script_vi=row["script_vi"],
            background_vi=row["background_vi"],
            image_prompt_en=row["image_prompt_en"],
            motion_prompt_en=row["motion_prompt_en"],
            resolution=row["resolution"],
            frame_path=row["frame_path"],
            clip_path=row["clip_path"],
            tts_path=row["tts_path"],
            qa1_result=QaStage1Result.model_validate(qa1_raw) if qa1_raw else None,
            qa1_retries=row["qa1_retries"],
            qa2_status=row["qa2_status"],
            qa2_retries=row["qa2_retries"],
            status=row["status"],
        )

    @staticmethod
    def _row_to_character(row: sqlite3.Row) -> CharacterProfile:
        return CharacterProfile(
            id=row["id"],
            name=row["name"],
            face_path=row["face_path"],
            body_path=row["body_path"],
            voice_id=row["voice_id"],
            notes=row["notes"],
            source=row["source"],
            created_at=row["created_at"],
        )

    @staticmethod
    def _row_to_formula(row: sqlite3.Row) -> TrendFormula:
        return TrendFormula(
            id=row["id"],
            source_url=row["source_url"],
            category=row["category"],
            title=row["title"],
            hook_pattern=row["hook_pattern"],
            pacing_sec_per_cut=row["pacing_sec_per_cut"],
            beat_map=[NarrativeBeat.model_validate(item) for item in json.loads(row["beat_map_json"])],
            lessons=[LessonCard.model_validate(item) for item in json.loads(row["lessons_json"])],
            why_it_works=row["why_it_works"],
            source_language=row["source_language"],
            duration_sec=row["duration_sec"],
            win_score=row["win_score"],
            usage_count=row["usage_count"],
            qa_pass_first_try_count=row["qa_pass_first_try_count"],
            created_at=row["created_at"],
        )

    @staticmethod
    def _row_to_qa_rule(row: sqlite3.Row) -> QaFixRule:
        return QaFixRule(
            id=row["id"],
            category=row["category"],
            failure_type=row["failure_type"],
            rule_en=row["rule_en"],
            source_note=row["source_note"],
            enabled=bool(row["enabled"]),
            hit_count=row["hit_count"],
            created_at=row["created_at"],
        )

    # ------------------------------------------------------------------
    # Runs
    # ------------------------------------------------------------------

    def create_run(self, req: dict[str, Any] | CreateRunRequest | RunRecord) -> RunRecord:
        if isinstance(req, RunRecord):
            record = req
        elif isinstance(req, CreateRunRequest):
            payload = {k: v for k, v in req.model_dump().items() if v is not None}
            record = RunRecord.model_validate(payload)
        else:
            cleaned = {k: v for k, v in dict(req).items() if v is not None or k in {"error"}}
            record = RunRecord.model_validate(cleaned)

        with self._lock:
            self._conn.execute(
                """
                INSERT INTO runs (
                    id, source_url, source_video_path, source_duration_sec, source_language,
                    contact_sheet_path, pinned_formula_id, learned_formula_id,
                    character_mode, character_id, custom_product_photos_json,
                    custom_product_note, extra_note, profile_name, flow_project_id,
                    status, step, pause_at_step3, run_mode, video_model,
                    output_mp4, output_srt, output_ass, product_lock_json,
                    lessons_json, narrative_beats_json, qa_status, qa2_result_json,
                    progress_message, exported, win_score_awarded, error,
                    created_at, updated_at
                ) VALUES (
                    ?, ?, ?, ?, ?,
                    ?, ?, ?,
                    ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, ?, ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, ?, ?, ?,
                    ?, ?
                )
                """,
                (
                    record.id,
                    record.source_url,
                    record.source_video_path,
                    record.source_duration_sec,
                    record.source_language,
                    record.contact_sheet_path,
                    record.pinned_formula_id,
                    record.learned_formula_id,
                    record.character_mode,
                    record.character_id,
                    _json_dumps(record.custom_product_photos),
                    record.custom_product_note,
                    record.extra_note,
                    record.profile_name,
                    record.flow_project_id,
                    record.status,
                    record.step,
                    1 if record.pause_at_step3 else 0,
                    record.run_mode,
                    record.video_model,
                    record.output_mp4,
                    record.output_srt,
                    record.output_ass,
                    _json_dumps(record.product_lock) if record.product_lock is not None else None,
                    _json_dumps(record.lessons),
                    _json_dumps(record.narrative_beats),
                    record.qa_status,
                    _json_dumps(record.qa2_result) if record.qa2_result is not None else None,
                    record.progress_message,
                    1 if record.exported else 0,
                    record.win_score_awarded,
                    record.error,
                    record.created_at,
                    record.updated_at,
                ),
            )
            self._conn.commit()
        return record

    def get_run(self, run_id: str) -> RunRecord | None:
        with self._lock:
            row = self._conn.execute("SELECT * FROM runs WHERE id = ?", (run_id,)).fetchone()
        return self._row_to_run(row) if row is not None else None

    def update_run(self, run_id: str, **fields: Any) -> RunRecord:
        if not fields:
            existing = self.get_run(run_id)
            if existing is None:
                raise KeyError(f"Run not found: {run_id}")
            return existing

        assignments: list[str] = []
        values: list[Any] = []
        has_updated_at = False

        for key, value in fields.items():
            if key in _RUN_JSON_FIELDS:
                col = _RUN_JSON_FIELDS[key]
                serialized = None if value is None else _json_dumps(value)
                assignments.append(f"{col} = ?")
                values.append(serialized)
            elif key in _RUN_BOOL_FIELDS:
                assignments.append(f"{key} = ?")
                values.append(1 if value else 0)
            elif key in _RUN_SCALAR_FIELDS:
                if key == "updated_at":
                    has_updated_at = True
                assignments.append(f"{key} = ?")
                values.append(value)
            else:
                raise ValueError(f"Unknown run field: {key}")

        if not has_updated_at:
            assignments.append("updated_at = ?")
            values.append(utc_now_iso())

        values.append(run_id)
        with self._lock:
            try:
                cursor = self._conn.execute(
                    f"UPDATE runs SET {', '.join(assignments)} WHERE id = ?",
                    values,
                )
                if cursor.rowcount == 0:
                    raise KeyError(f"Run not found: {run_id}")
                row = self._conn.execute(
                    "SELECT * FROM runs WHERE id = ?", (run_id,)
                ).fetchone()
                result = self._row_to_run(row)
                self._conn.commit()
                return result
            except Exception:
                self._conn.rollback()
                raise

    def list_recent_runs(self, limit: int = 10) -> list[RunRecord]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT * FROM runs ORDER BY created_at DESC, rowid DESC LIMIT ?",
                (limit,),
            ).fetchall()
        return [self._row_to_run(row) for row in rows]

    def list_interrupted_runs(self) -> list[RunRecord]:
        placeholders = ", ".join("?" for _ in INTERRUPTED_STATUSES)
        with self._lock:
            rows = self._conn.execute(
                f"SELECT * FROM runs WHERE status IN ({placeholders}) ORDER BY created_at DESC, rowid DESC",
                INTERRUPTED_STATUSES,
            ).fetchall()
        return [self._row_to_run(row) for row in rows]

    # ------------------------------------------------------------------
    # Shots
    # ------------------------------------------------------------------

    def upsert_shots(self, run_id: str, shots: list[ShotSpec]) -> None:
        with self._lock:
            for shot in shots:
                shot_id = shot.id or f"shot_{uuid.uuid4().hex[:10]}"
                qa1_json = (
                    _json_dumps(shot.qa1_result) if shot.qa1_result is not None else None
                )
                self._conn.execute(
                    """
                    INSERT INTO shots (
                        id, run_id, shot_index, duration_sec, estimated_duration_sec,
                        beat_role, camera_angle, label_visible, script_vi, background_vi,
                        image_prompt_en, motion_prompt_en, resolution, frame_path, clip_path,
                        tts_path, qa1_json, qa1_retries, qa2_status, qa2_retries, status
                    ) VALUES (
                        ?, ?, ?, ?, ?,
                        ?, ?, ?, ?, ?,
                        ?, ?, ?, ?, ?,
                        ?, ?, ?, ?, ?, ?
                    )
                    ON CONFLICT(run_id, shot_index) DO UPDATE SET
                        duration_sec = excluded.duration_sec,
                        estimated_duration_sec = excluded.estimated_duration_sec,
                        beat_role = excluded.beat_role,
                        camera_angle = excluded.camera_angle,
                        label_visible = excluded.label_visible,
                        script_vi = excluded.script_vi,
                        background_vi = excluded.background_vi,
                        image_prompt_en = excluded.image_prompt_en,
                        motion_prompt_en = excluded.motion_prompt_en,
                        resolution = excluded.resolution,
                        frame_path = excluded.frame_path,
                        clip_path = excluded.clip_path,
                        tts_path = excluded.tts_path,
                        qa1_json = excluded.qa1_json,
                        qa1_retries = excluded.qa1_retries,
                        qa2_status = excluded.qa2_status,
                        qa2_retries = excluded.qa2_retries,
                        status = excluded.status
                    """,
                    (
                        shot_id,
                        run_id,
                        shot.shot_index,
                        shot.duration_sec,
                        shot.estimated_duration_sec,
                        shot.beat_role,
                        shot.camera_angle,
                        1 if shot.label_visible else 0,
                        shot.script_vi,
                        shot.background_vi,
                        shot.image_prompt_en,
                        shot.motion_prompt_en,
                        shot.resolution,
                        shot.frame_path,
                        shot.clip_path,
                        shot.tts_path,
                        qa1_json,
                        shot.qa1_retries,
                        shot.qa2_status,
                        shot.qa2_retries,
                        shot.status,
                    ),
                )
            self._conn.commit()

    def get_shots(self, run_id: str) -> list[ShotSpec]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT * FROM shots WHERE run_id = ? ORDER BY shot_index ASC",
                (run_id,),
            ).fetchall()
        return [self._row_to_shot(row) for row in rows]

    def update_shot(self, run_id: str, shot_index: int, **fields: Any) -> ShotSpec:
        if not fields:
            with self._lock:
                row = self._conn.execute(
                    "SELECT * FROM shots WHERE run_id = ? AND shot_index = ?",
                    (run_id, shot_index),
                ).fetchone()
            if row is None:
                raise KeyError(f"Shot not found: run_id={run_id}, shot_index={shot_index}")
            return self._row_to_shot(row)

        assignments: list[str] = []
        values: list[Any] = []
        for key, value in fields.items():
            if key == "qa1_result":
                assignments.append("qa1_json = ?")
                values.append(None if value is None else _json_dumps(value))
            elif key == "label_visible":
                assignments.append("label_visible = ?")
                values.append(1 if value else 0)
            elif key in _SHOT_SCALAR_FIELDS:
                assignments.append(f"{key} = ?")
                values.append(value)
            else:
                raise ValueError(f"Unknown shot field: {key}")

        values.extend([run_id, shot_index])
        with self._lock:
            try:
                cursor = self._conn.execute(
                    f"UPDATE shots SET {', '.join(assignments)} WHERE run_id = ? AND shot_index = ?",
                    values,
                )
                if cursor.rowcount == 0:
                    raise KeyError(f"Shot not found: run_id={run_id}, shot_index={shot_index}")
                row = self._conn.execute(
                    "SELECT * FROM shots WHERE run_id = ? AND shot_index = ?",
                    (run_id, shot_index),
                ).fetchone()
                result = self._row_to_shot(row)
                self._conn.commit()
                return result
            except Exception:
                self._conn.rollback()
                raise

    # ------------------------------------------------------------------
    # Characters
    # ------------------------------------------------------------------

    def list_characters(self) -> list[CharacterProfile]:
        with self._lock:
            rows = self._conn.execute(
                "SELECT * FROM characters ORDER BY created_at ASC, rowid ASC"
            ).fetchall()
        return [self._row_to_character(row) for row in rows]

    def get_character(self, char_id: str) -> CharacterProfile | None:
        with self._lock:
            row = self._conn.execute(
                "SELECT * FROM characters WHERE id = ?", (char_id,)
            ).fetchone()
        return self._row_to_character(row) if row is not None else None

    def create_character(self, profile: CharacterProfile) -> CharacterProfile:
        with self._lock:
            self._conn.execute(
                """
                INSERT INTO characters (id, name, face_path, body_path, voice_id, notes, source, created_at)
                VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    profile.id,
                    profile.name,
                    profile.face_path,
                    profile.body_path,
                    profile.voice_id,
                    profile.notes,
                    profile.source,
                    profile.created_at,
                ),
            )
            self._conn.commit()
        return profile

    def delete_character(self, char_id: str) -> bool:
        with self._lock:
            cursor = self._conn.execute("DELETE FROM characters WHERE id = ?", (char_id,))
            self._conn.commit()
        return cursor.rowcount > 0

    # ------------------------------------------------------------------
    # Trend Formulas (Self-Improvement Library)
    # ------------------------------------------------------------------

    def _insert_trend_formula(self, formula: TrendFormula) -> None:
        self._conn.execute(
            """
            INSERT INTO trend_formulas (
                id, source_url, category, title, hook_pattern, pacing_sec_per_cut,
                beat_map_json, lessons_json, why_it_works, source_language,
                duration_sec, win_score, usage_count, qa_pass_first_try_count, created_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            (
                formula.id,
                formula.source_url.strip(),
                formula.category,
                formula.title,
                formula.hook_pattern,
                formula.pacing_sec_per_cut,
                _json_dumps(formula.beat_map),
                _json_dumps(formula.lessons),
                formula.why_it_works,
                formula.source_language,
                formula.duration_sec,
                formula.win_score,
                formula.usage_count,
                formula.qa_pass_first_try_count,
                formula.created_at,
            ),
        )

    def upsert_trend_formula(self, formula: TrendFormula) -> TrendFormula:
        """Insert a trend formula or update descriptive fields when deduplicating by source_url.

        On conflict with an existing non-empty source_url, the existing id, created_at,
        win_score, usage_count, and qa_pass_first_try_count are preserved.
        """
        norm_url = formula.source_url.strip()
        with self._lock:
            existing: sqlite3.Row | None = None
            if norm_url:
                existing = self._conn.execute(
                    "SELECT * FROM trend_formulas WHERE source_url = ?",
                    (norm_url,),
                ).fetchone()
            if existing is None:
                existing = self._conn.execute(
                    "SELECT * FROM trend_formulas WHERE id = ?",
                    (formula.id,),
                ).fetchone()

            if existing is not None:
                self._conn.execute(
                    """
                    UPDATE trend_formulas
                    SET category = ?,
                        title = ?,
                        hook_pattern = ?,
                        pacing_sec_per_cut = ?,
                        beat_map_json = ?,
                        lessons_json = ?,
                        why_it_works = ?,
                        source_language = ?,
                        duration_sec = ?
                    WHERE id = ?
                    """,
                    (
                        formula.category,
                        formula.title,
                        formula.hook_pattern,
                        formula.pacing_sec_per_cut,
                        _json_dumps(formula.beat_map),
                        _json_dumps(formula.lessons),
                        formula.why_it_works,
                        formula.source_language,
                        formula.duration_sec,
                        existing["id"],
                    ),
                )
                self._conn.commit()
                row = self._conn.execute(
                    "SELECT * FROM trend_formulas WHERE id = ?", (existing["id"],)
                ).fetchone()
                return self._row_to_formula(row)

            self._insert_trend_formula(formula)
            self._conn.commit()
            row = self._conn.execute(
                "SELECT * FROM trend_formulas WHERE id = ?", (formula.id,)
            ).fetchone()
        return self._row_to_formula(row)

    def get_trend_formula(self, formula_id: str) -> TrendFormula | None:
        with self._lock:
            row = self._conn.execute(
                "SELECT * FROM trend_formulas WHERE id = ?", (formula_id,)
            ).fetchone()
        return self._row_to_formula(row) if row is not None else None

    def list_trend_formulas(
        self,
        category: str | None = None,
        query: str | None = None,
    ) -> list[TrendFormula]:
        clauses: list[str] = []
        params: list[Any] = []
        if category and category.strip() and category.strip() != "Tất cả":
            clauses.append("category = ?")
            params.append(category.strip())

        sql = "SELECT * FROM trend_formulas"
        if clauses:
            sql += " WHERE " + " AND ".join(clauses)
        sql += " ORDER BY win_score DESC, qa_pass_first_try_count DESC, created_at DESC, rowid DESC"

        with self._lock:
            rows = self._conn.execute(sql, params).fetchall()
        results = [self._row_to_formula(row) for row in rows]
        if query and query.strip():
            # SQLite LOWER() only folds ASCII; filter Python-side for full Unicode Vietnamese text.
            needle = query.strip().casefold()
            results = [
                f
                for f in results
                if needle in f.title.casefold()
                or needle in f.hook_pattern.casefold()
                or needle in f.why_it_works.casefold()
                or needle in f.category.casefold()
            ]
        return results

    def get_top_formulas(self, category: str, limit: int = 3) -> list[TrendFormula]:
        with self._lock:
            rows = self._conn.execute(
                """
                SELECT * FROM trend_formulas
                WHERE category = ?
                ORDER BY win_score DESC, qa_pass_first_try_count DESC, created_at DESC, rowid DESC
                LIMIT ?
                """,
                (category, limit),
            ).fetchall()
        return [self._row_to_formula(row) for row in rows]

    def award_formula_score(
        self,
        formula_id: str,
        delta: int,
        first_try_qa: bool = False,
    ) -> None:
        if delta == 0 and not first_try_qa:
            return
        with self._lock:
            self._conn.execute(
                """
                UPDATE trend_formulas
                SET win_score = win_score + ?,
                    qa_pass_first_try_count = qa_pass_first_try_count + ?
                WHERE id = ?
                """,
                (delta, 1 if first_try_qa else 0, formula_id),
            )
            self._conn.commit()

    # ------------------------------------------------------------------
    # QA Fix Rules
    # ------------------------------------------------------------------

    def add_or_bump_qa_rule(self, rule: QaFixRule) -> QaFixRule:
        rule_text = rule.rule_en.strip()
        if not rule_text:
            raise ValueError("rule_en must not be blank")
        category = rule.category.strip()
        failure_type = rule.failure_type.strip()
        norm = rule_text.lower()
        with self._lock:
            existing = self._conn.execute(
                """
                SELECT * FROM qa_fix_rules
                WHERE category = ? AND failure_type = ? AND rule_en_norm = ?
                """,
                (category, failure_type, norm),
            ).fetchone()
            if existing is not None:
                source_note = existing["source_note"] or rule.source_note
                self._conn.execute(
                    """
                    UPDATE qa_fix_rules
                    SET hit_count = hit_count + 1,
                        source_note = ?
                    WHERE id = ?
                    """,
                    (source_note, existing["id"]),
                )
                self._conn.commit()
                row = self._conn.execute(
                    "SELECT * FROM qa_fix_rules WHERE id = ?", (existing["id"],)
                ).fetchone()
                return self._row_to_qa_rule(row)

            self._conn.execute(
                """
                INSERT INTO qa_fix_rules (
                    id, category, failure_type, rule_en, rule_en_norm,
                    source_note, enabled, hit_count, created_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
                """,
                (
                    rule.id,
                    category,
                    failure_type,
                    rule_text,
                    norm,
                    rule.source_note,
                    1 if rule.enabled else 0,
                    max(1, rule.hit_count),
                    rule.created_at,
                ),
            )
            self._conn.commit()
            row = self._conn.execute(
                "SELECT * FROM qa_fix_rules WHERE id = ?", (rule.id,)
            ).fetchone()
        return self._row_to_qa_rule(row)

    def list_qa_rules(
        self,
        category: str | None = None,
        enabled_only: bool = False,
        limit: int = 50,
    ) -> list[QaFixRule]:
        clauses: list[str] = []
        params: list[Any] = []
        if category and category.strip() and category.strip() != "Tất cả":
            clauses.append("category = ?")
            params.append(category.strip())
        if enabled_only:
            clauses.append("enabled = 1")

        sql = "SELECT * FROM qa_fix_rules"
        if clauses:
            sql += " WHERE " + " AND ".join(clauses)
        sql += " ORDER BY hit_count DESC, created_at DESC, rowid DESC LIMIT ?"
        params.append(limit)

        with self._lock:
            rows = self._conn.execute(sql, params).fetchall()
        return [self._row_to_qa_rule(row) for row in rows]

    def toggle_qa_rule(self, rule_id: str, enabled: bool) -> QaFixRule:
        with self._lock:
            cursor = self._conn.execute(
                "UPDATE qa_fix_rules SET enabled = ? WHERE id = ?",
                (1 if enabled else 0, rule_id),
            )
            self._conn.commit()
            if cursor.rowcount == 0:
                raise KeyError(f"QA fix rule not found: {rule_id}")
            row = self._conn.execute(
                "SELECT * FROM qa_fix_rules WHERE id = ?", (rule_id,)
            ).fetchone()
        return self._row_to_qa_rule(row)

    # ------------------------------------------------------------------
    # App Settings
    # ------------------------------------------------------------------

    def get_settings(self) -> AppSettings:
        with self._lock:
            row = self._conn.execute(
                "SELECT value_json FROM settings WHERE key = 'app_settings'"
            ).fetchone()
        if row is None:
            return AppSettings()
        return AppSettings.model_validate(json.loads(row["value_json"]))

    def update_settings(self, settings: AppSettings) -> AppSettings:
        with self._lock:
            self._conn.execute(
                """
                INSERT INTO settings (key, value_json)
                VALUES ('app_settings', ?)
                ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json
                """,
                (_json_dumps(settings),),
            )
            self._conn.commit()
        return settings
