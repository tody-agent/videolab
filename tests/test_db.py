from __future__ import annotations

from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import pytest
from PIL import Image
from pydantic import ValidationError

from backend.config import load_config
from backend.db import Database
from backend.models import (
    AppSettings,
    CharacterProfile,
    LessonCard,
    NarrativeBeat,
    ProductLockSpec,
    QaFixRule,
    QaStage1Result,
    QaStage2Result,
    ShotSpec,
    TrendFormula,
)


def test_load_config_and_ensure_dirs(tmp_path: Path) -> None:
    cfg = load_config(tmp_path)
    assert cfg.repo_root == tmp_path.resolve()
    assert cfg.data_dir == tmp_path.resolve() / "backend" / "data"
    assert cfg.db_path == cfg.data_dir / "videolab.db"
    assert cfg.runs_dir == cfg.data_dir / "runs"
    assert cfg.characters_dir == cfg.data_dir / "characters"
    assert cfg.bgm_dir == cfg.data_dir / "bgm"
    assert cfg.cache_dir == cfg.data_dir / "cache"
    assert cfg.exports_dir == cfg.data_dir / "exports"
    assert cfg.frontend_dist_dir == tmp_path.resolve() / "frontend" / "dist"

    cfg.ensure_dirs()
    for path in (
        cfg.data_dir,
        cfg.runs_dir,
        cfg.characters_dir,
        cfg.bgm_dir,
        cfg.cache_dir,
        cfg.exports_dir,
    ):
        assert path.is_dir()
    assert not cfg.frontend_dist_dir.exists()


def test_schema_init_without_seeds_is_empty(tmp_path: Path) -> None:
    db_path = tmp_path / "empty.db"
    with Database(db_path=db_path, seed_defaults=False) as db:
        assert db.list_characters() == []
        assert db.list_trend_formulas() == []
        assert db.list_qa_rules() == []
        assert db.list_recent_runs() == []
        assert db.list_interrupted_runs() == []
        settings = db.get_settings()
        assert settings.default_profile == "default"
        assert settings.default_video_model == "omni-1.2"
        assert settings.bgm_enabled is False


def test_schema_init_with_seeds_creates_png_avatars_and_formulas(tmp_path: Path) -> None:
    db_path = tmp_path / "seeded.db"
    chars_dir = tmp_path / "characters"

    with Database(db_path=db_path, characters_dir=chars_dir, seed_defaults=True) as db:
        chars = db.list_characters()
        assert len(chars) == 3
        assert {c.name for c in chars} == {"Linh", "Nora", "Zuri"}
        for char in chars:
            face = Path(char.face_path)
            assert face.is_file(), f"Missing avatar PNG for {char.name}: {face}"
            with Image.open(face) as img:
                assert img.format == "PNG"
                assert img.size == (400, 400)

        formulas = db.list_trend_formulas()
        assert len(formulas) == 3
        assert {f.category for f in formulas} == {"Mỹ phẩm", "Gia dụng", "Thời trang"}
        for formula in formulas:
            assert len(formula.lessons) >= 1
            assert len(formula.beat_map) >= 1
            assert formula.why_it_works.strip() != ""

    # Re-opening must be idempotent and not duplicate seeded rows
    with Database(db_path=db_path, characters_dir=chars_dir, seed_defaults=True) as db:
        assert len(db.list_characters()) == 3
        assert len(db.list_trend_formulas()) == 3


def test_trend_formula_dedup_by_source_url_and_top_ordering(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        url = "https://www.tiktok.com/@shop/video/123456"
        first = db.upsert_trend_formula(
            TrendFormula(
                source_url=url,
                category="Mỹ phẩm",
                title="Hook cận cảnh chai serum",
                hook_pattern="Mở đầu câu hỏi ngắn 2s",
                pacing_sec_per_cut=3.5,
                beat_map=[NarrativeBeat(window_label="0–3s", start_sec=0, end_sec=3, role="Hook", summary_vi="Nêu vấn đề")],
                lessons=[LessonCard(title="Hook nhanh", category="Hook", insight_vi="Vào thẳng sản phẩm", takeaway_vi="Cắt ngắn")],
                why_it_works="Giữ chân người xem trong 3 giây đầu.",
                win_score=2,
            )
        )
        # Re-upserting same source_url should update content while keeping same id & score
        updated = db.upsert_trend_formula(
            TrendFormula(
                source_url=url,
                category="Mỹ phẩm",
                title="Hook cận cảnh chai serum v2",
                hook_pattern="Mở đầu tay cầm dưới nắng",
                pacing_sec_per_cut=3.0,
                why_it_works="Tăng độ tin cậy góc quay thực tế.",
                win_score=0,
            )
        )
        assert updated.id == first.id
        assert updated.title == "Hook cận cảnh chai serum v2"
        assert updated.win_score == 2

        db.upsert_trend_formula(
            TrendFormula(
                source_url="https://www.tiktok.com/@shop/video/2",
                category="Mỹ phẩm",
                title="Test kết cấu serum",
                win_score=7,
            )
        )
        db.upsert_trend_formula(
            TrendFormula(
                source_url="https://www.tiktok.com/@shop/video/3",
                category="Mỹ phẩm",
                title="So sánh trước sau an toàn",
                win_score=5,
            )
        )
        db.upsert_trend_formula(
            TrendFormula(
                source_url="https://www.tiktok.com/@shop/video/4",
                category="Mỹ phẩm",
                title="Unboxing nhanh",
                win_score=1,
            )
        )
        db.upsert_trend_formula(
            TrendFormula(
                source_url="https://www.tiktok.com/@shop/video/5",
                category="Gia dụng",
                title="Nồi chiên gọn bếp",
                win_score=99,
            )
        )
        # Two formulas with empty source_url must NOT collide with each other
        empty_a = db.upsert_trend_formula(TrendFormula(source_url="", category="Khác", title="Mẫu A"))
        empty_b = db.upsert_trend_formula(TrendFormula(source_url="", category="Khác", title="Mẫu B"))
        assert empty_a.id != empty_b.id

        top3 = db.get_top_formulas("Mỹ phẩm", limit=3)
        assert [f.win_score for f in top3] == [7, 5, 2]
        assert len(db.list_trend_formulas(category="Tất cả")) == 7
        assert len(db.list_trend_formulas(query="nồi chiên")) == 1
        assert db.get_trend_formula(first.id) is not None
        assert db.get_trend_formula("missing_id") is None


def test_award_formula_score_semantics(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        formula = db.upsert_trend_formula(
            TrendFormula(
                source_url="https://www.tiktok.com/@demo/video/99",
                category="Mỹ phẩm",
                title="Công thức chuẩn",
                win_score=0,
                qa_pass_first_try_count=0,
            )
        )

        # First-try QA pass awards +1 win_score and +1 qa_pass_first_try_count
        db.award_formula_score(formula.id, delta=1, first_try_qa=True)
        after_qa = db.get_trend_formula(formula.id)
        assert after_qa is not None
        assert after_qa.win_score == 1
        assert after_qa.qa_pass_first_try_count == 1

        # Clean export awards +2 win_score without incrementing qa_pass_first_try_count
        db.award_formula_score(formula.id, delta=2, first_try_qa=False)
        after_export = db.get_trend_formula(formula.id)
        assert after_export is not None
        assert after_export.win_score == 3
        assert after_export.qa_pass_first_try_count == 1

        # Zero delta and first_try_qa=False must leave score and counter unchanged
        db.award_formula_score(formula.id, delta=0, first_try_qa=False)
        after_zero = db.get_trend_formula(formula.id)
        assert after_zero is not None
        assert after_zero.win_score == 3
        assert after_zero.qa_pass_first_try_count == 1


def test_qa_fix_rules_dedup_and_toggle(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        r1 = db.add_or_bump_qa_rule(
            QaFixRule(
                category="Mỹ phẩm",
                failure_type="scale_accuracy",
                rule_en="Keep bottle height at 55% of adult palm height.",
                source_note="QA1 shot 2",
            )
        )
        r2 = db.add_or_bump_qa_rule(
            QaFixRule(
                category="Mỹ phẩm",
                failure_type="scale_accuracy",
                rule_en="  keep bottle height at 55% of adult palm height. ",
                source_note="QA1 retry",
            )
        )
        assert r1.id == r2.id
        assert r2.hit_count == 2

        r3 = db.add_or_bump_qa_rule(
            QaFixRule(
                category="Gia dụng",
                failure_type="label_text_legibility",
                rule_en="Orient front label squarely toward camera lens.",
            )
        )
        assert r3.id != r1.id

        all_beauty = db.list_qa_rules(category="Mỹ phẩm", enabled_only=True)
        assert [r.id for r in all_beauty] == [r1.id]

        toggled = db.toggle_qa_rule(r1.id, enabled=False)
        assert toggled.enabled is False
        assert db.list_qa_rules(category="Mỹ phẩm", enabled_only=True) == []
        assert [r.id for r in db.list_qa_rules(category="Mỹ phẩm", enabled_only=False)] == [r1.id]

        with pytest.raises(KeyError):
            db.toggle_qa_rule("nonexistent", enabled=True)


def test_runs_recent_limit_interrupted_and_shots_crud(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        statuses = [
            "queued",
            "running",
            "needs_frame_fix",
            "paused_step3",
            "completed",
            "completed_with_warnings",
            "policy_blocked",
            "failed",
            "cancelled",
            "completed",
            "running",
            "completed",
        ]
        created_ids: list[str] = []
        for idx, status in enumerate(statuses):
            run = db.create_run(
                {
                    "source_url": f"https://www.tiktok.com/@u/video/{idx}",
                    "status": status,
                    "step": 4 if status.startswith("completed") else 2,
                    "pause_at_step3": status == "paused_step3",
                }
            )
            created_ids.append(run.id)

        recent = db.list_recent_runs(limit=10)
        assert len(recent) == 10
        assert [r.id for r in recent] == list(reversed(created_ids[-10:]))

        interrupted = db.list_interrupted_runs()
        expected_interrupted = {
            created_ids[i]
            for i, s in enumerate(statuses)
            if s in {"queued", "running", "needs_frame_fix", "paused_step3"}
        }
        assert {r.id for r in interrupted} == expected_interrupted

        target_id = created_ids[0]
        updated_run = db.update_run(
            target_id,
            status="completed",
            step=4,
            product_lock=ProductLockSpec(
                category="Mỹ phẩm",
                product_name="Serum Vitamin C 15%",
                exact_label_text=["VITAMIN C", "30ML"],
            ),
            qa2_result=QaStage2Result(passed=True, summary_vi="Đạt toàn bộ kiểm duyệt."),
        )
        assert updated_run.status == "completed"
        assert updated_run.product_lock is not None
        assert updated_run.product_lock.product_name == "Serum Vitamin C 15%"
        assert updated_run.qa2_result is not None
        assert updated_run.qa2_result.passed is True

        shots = [
            ShotSpec(shot_index=0, duration_sec=4.0, script_vi="Cảnh mở đầu"),
            ShotSpec(shot_index=1, duration_sec=5.0, script_vi="Cảnh thử kết cấu"),
        ]
        db.upsert_shots(target_id, shots)
        loaded_shots = db.get_shots(target_id)
        assert [s.shot_index for s in loaded_shots] == [0, 1]

        shot1 = db.update_shot(
            target_id,
            1,
            script_vi="Cảnh thử kết cấu trên tay",
            qa1_result=QaStage1Result(
                passed=True,
                product_identity=96.0,
                label_text_legibility=92.0,
                scale_accuracy=95.0,
            ),
            qa1_retries=1,
        )
        assert shot1.script_vi == "Cảnh thử kết cấu trên tay"
        assert shot1.qa1_result is not None
        assert shot1.qa1_result.product_identity == 96.0
        assert shot1.qa1_retries == 1

        # Re-upserting shot 0 updates in place without duplicating
        db.upsert_shots(
            target_id,
            [ShotSpec(shot_index=0, duration_sec=4.5, script_vi="Cảnh mở đầu v2")],
        )
        assert len(db.get_shots(target_id)) == 2
        assert db.get_shots(target_id)[0].script_vi == "Cảnh mở đầu v2"

        with pytest.raises(KeyError):
            db.update_shot(target_id, 99, script_vi="missing")
        with pytest.raises(KeyError):
            db.update_run("missing_run", step=2)


def test_characters_crud_settings_and_thread_safety(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        char = db.create_character(
            CharacterProfile(
                name="Minh",
                face_path="/tmp/minh_face.png",
                body_path="/tmp/minh_body.png",
                voice_id="vi-VN-NamMinhNeural",
                notes="Gọn gàng",
            )
        )
        fetched = db.get_character(char.id)
        assert fetched is not None
        assert fetched.name == "Minh"
        assert fetched.voice_id == "vi-VN-NamMinhNeural"
        assert db.delete_character(char.id) is True
        assert db.delete_character(char.id) is False
        assert db.get_character(char.id) is None

        new_settings = AppSettings(
            profiles=["default", "acc2"],
            default_profile="acc2",
            default_video_model="veo-lite",
            agy_model="gemini-3-pro",
            bgm_enabled=True,
            bgm_filename="soft.mp3",
            bgm_volume=0.2,
            use_chrome_cookies=True,
            default_run_mode="demo",
        )
        saved = db.update_settings(new_settings)
        assert saved == new_settings
        assert db.get_settings() == new_settings

        # Concurrent writes across threads should never raise sqlite locking errors
        def worker(i: int) -> str:
            r = db.create_run({"source_url": f"https://tiktok.com/@t/video/{i}"})
            return r.id

        with ThreadPoolExecutor(max_workers=4) as pool:
            ids = list(pool.map(worker, range(12)))
        assert len(set(ids)) == 12
        assert len(db.list_recent_runs(limit=20)) == 12


def test_invalid_updates_rollback_without_corrupting_rows(tmp_path: Path) -> None:
    with Database(tmp_path / "db.sqlite", seed_defaults=False) as db:
        run = db.create_run(
            {
                "source_url": "https://www.tiktok.com/@shop/video/safe",
                "status": "queued",
                "step": 1,
                "custom_product_photos": ["/tmp/p1.png"],
                "product_lock": ProductLockSpec(
                    category="Mỹ phẩm",
                    product_name="Serum Gốc",
                ),
            }
        )
        db.upsert_shots(
            run.id,
            [
                ShotSpec(
                    shot_index=0,
                    duration_sec=4.0,
                    script_vi="Lời thoại ban đầu",
                    qa1_result=QaStage1Result(
                        passed=True,
                        product_identity=95.0,
                        label_text_legibility=90.0,
                        scale_accuracy=94.0,
                    ),
                )
            ],
        )

        # Invalid enum / JSON shapes / unknown field on update_run must roll back
        for bad_kwargs in (
            {"status": "invalid"},
            {"custom_product_photos": "not-a-list"},
            {"product_lock": {"estimated_dimensions_cm": "not-a-dict"}},
            {"qa2_result": {"retry_route": "unknown_route"}},
        ):
            with pytest.raises(ValidationError):
                db.update_run(run.id, **bad_kwargs)

        with pytest.raises(ValueError, match="Unknown run field"):
            db.update_run(run.id, nonexistent_col="x")

        persisted_run = db.get_run(run.id)
        assert persisted_run is not None
        assert persisted_run.status == "queued"
        assert persisted_run.custom_product_photos == ["/tmp/p1.png"]
        assert persisted_run.product_lock is not None
        assert persisted_run.product_lock.product_name == "Serum Gốc"
        assert persisted_run.qa2_result is None
        assert [r.id for r in db.list_recent_runs(limit=5)] == [run.id]

        # Malformed qa1_result / scalar type / unknown field on update_shot must roll back
        for bad_shot_kwargs in (
            {"qa1_result": {"product_identity": "not-a-float"}},
            {"qa1_result": "not-an-object"},
            {"duration_sec": "oops"},
        ):
            with pytest.raises(ValidationError):
                db.update_shot(run.id, 0, **bad_shot_kwargs)

        with pytest.raises(ValueError, match="Unknown shot field"):
            db.update_shot(run.id, 0, nonexistent_col="x")

        shots = db.get_shots(run.id)
        assert len(shots) == 1
        assert shots[0].script_vi == "Lời thoại ban đầu"
        assert shots[0].duration_sec == 4.0
        assert shots[0].qa1_result is not None
        assert shots[0].qa1_result.product_identity == 95.0

