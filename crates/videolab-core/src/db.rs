use crate::models::{
    new_id, utc_now_iso, AppSettings, CharacterProfile, LessonCard, NarrativeBeat, ProductLockSpec,
    QaFixRule, QaStage1Result, QaStage2Result, RemakeComparisonReport, RunRecord, ShotSpec,
    TrendFormula, VideoForensicsReport, DEFAULT_VOICE_PRESET,
};
use crate::pipeline::imaging::generate_starter_avatar;
use rusqlite::{params, Connection, OptionalExtension, Row};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const INTERRUPTED_STATUSES: [&str; 4] = ["queued", "running", "needs_frame_fix", "paused_step3"];

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    pub db_path: PathBuf,
    pub characters_dir: Option<PathBuf>,
}

#[derive(Debug, Default, Clone)]
pub struct RunPatch {
    pub source_video_path: Option<Option<String>>,
    pub source_duration_sec: Option<f64>,
    pub source_language: Option<String>,
    pub contact_sheet_path: Option<Option<String>>,
    pub learned_formula_id: Option<Option<String>>,
    pub flow_project_id: Option<Option<String>>,
    pub status: Option<String>,
    pub step: Option<i64>,
    pub output_mp4: Option<Option<String>>,
    pub output_srt: Option<Option<String>>,
    pub output_ass: Option<Option<String>>,
    pub product_lock: Option<Option<ProductLockSpec>>,
    pub source_forensics: Option<Option<VideoForensicsReport>>,
    pub output_forensics: Option<Option<VideoForensicsReport>>,
    pub forensics_comparison: Option<Option<RemakeComparisonReport>>,
    pub lessons: Option<Vec<LessonCard>>,
    pub narrative_beats: Option<Vec<NarrativeBeat>>,
    pub qa_status: Option<String>,
    pub qa2_result: Option<Option<QaStage2Result>>,
    pub progress_message: Option<String>,
    pub exported: Option<bool>,
    pub win_score_awarded: Option<i64>,
    pub error: Option<Option<String>>,
}

#[derive(Debug, Default, Clone)]
pub struct ShotPatch {
    pub duration_sec: Option<f64>,
    pub estimated_duration_sec: Option<f64>,
    pub script_vi: Option<String>,
    pub background_vi: Option<String>,
    pub image_prompt_en: Option<String>,
    pub motion_prompt_en: Option<String>,
    pub frame_path: Option<Option<String>>,
    pub clip_path: Option<Option<String>>,
    pub tts_path: Option<Option<String>>,
    pub qa1_result: Option<Option<QaStage1Result>>,
    pub qa1_retries: Option<i64>,
    pub qa2_status: Option<String>,
    pub qa2_retries: Option<i64>,
    pub status: Option<String>,
}

impl Database {
    pub fn open(
        db_path: impl AsRef<Path>,
        characters_dir: Option<PathBuf>,
        seed_defaults: bool,
    ) -> Result<Self, String> {
        let db_path = db_path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let conn = Connection::open(&db_path).map_err(|e| format!("SQLite open error: {e}"))?;
        conn.busy_timeout(std::time::Duration::from_secs(15))
            .map_err(|e| e.to_string())?;

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            db_path,
            characters_dir,
        };
        db.init_schema()?;
        if seed_defaults {
            db.seed_defaults()?;
        }
        Ok(db)
    }

    fn init_schema(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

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
                source_forensics_json TEXT,
                output_forensics_json TEXT,
                forensics_comparison_json TEXT,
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
                voice_id TEXT NOT NULL DEFAULT 'vi_female_natural',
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
                forensics_json TEXT,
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
            "#,
        )
        .map_err(|e| format!("Schema init error: {e}"))?;

        ensure_column_exists(&conn, "runs", "source_forensics_json", "TEXT")?;
        ensure_column_exists(&conn, "runs", "output_forensics_json", "TEXT")?;
        ensure_column_exists(&conn, "runs", "forensics_comparison_json", "TEXT")?;
        ensure_column_exists(&conn, "trend_formulas", "forensics_json", "TEXT")?;
        Ok(())
    }

    fn seed_defaults(&self) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let char_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM characters", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;

        if char_count == 0 {
            if let Some(ref dir) = self.characters_dir {
                fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let starters = [
                (
                    "char_linh",
                    "Linh",
                    "linh_face.png",
                    DEFAULT_VOICE_PRESET,
                    "Phong cách review mỹ phẩm gần gũi, ánh sáng tự nhiên, nói rõ chữ.",
                    ([242, 224, 214], [214, 179, 165], [146, 94, 78]),
                ),
                (
                    "char_nora",
                    "Nora",
                    "nora_face.png",
                    DEFAULT_VOICE_PRESET,
                    "Phong cách gia dụng tối giản Japandi, giọng ấm áp đáng tin cậy.",
                    ([219, 228, 222], [171, 191, 180], [74, 102, 88]),
                ),
                (
                    "char_zuri",
                    "Zuri",
                    "zuri_face.png",
                    DEFAULT_VOICE_PRESET,
                    "Phong cách thời trang năng động, góc quay trẻ trung bắt nhịp nhanh.",
                    ([222, 226, 238], [174, 185, 214], [78, 92, 134]),
                ),
            ];

            for (id, name, filename, voice_id, notes, palette) in starters {
                let mut face_path = String::new();
                if let Some(ref dir) = self.characters_dir {
                    let target = dir.join(filename);
                    let _ = generate_starter_avatar(&target, name, palette);
                    face_path = fs::canonicalize(&target)
                        .unwrap_or(target)
                        .to_string_lossy()
                        .to_string();
                }
                let created_at = utc_now_iso();
                conn.execute(
                    "INSERT INTO characters (id, name, face_path, body_path, voice_id, notes, source, created_at)
                     VALUES (?1, ?2, ?3, NULL, ?4, ?5, 'starter', ?6)",
                    params![id, name, face_path, voice_id, notes, created_at],
                )
                .map_err(|e| e.to_string())?;
            }
        }

        let formula_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM trend_formulas", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        if formula_count == 0 {
            for formula in starter_formulas() {
                insert_formula_tx(&conn, &formula)?;
            }
        }
        Ok(())
    }

    pub fn recover_stale_runs(&self) -> Result<usize, String> {
        let stale = self.list_interrupted_runs()?;
        let mut count = 0;
        for run in stale {
            if run.status == "queued" || run.status == "running" {
                self.update_run(
                    &run.id,
                    RunPatch {
                        status: Some("failed".to_string()),
                        progress_message: Some(
                            "Bị gián đoạn khi khởi động lại ứng dụng — bấm Tiếp tục để chạy tiếp"
                                .to_string(),
                        ),
                        error: Some(Some(
                            "interrupted: Lượt chạy bị gián đoạn khi khởi động lại ứng dụng. Bạn có thể bấm Tiếp tục để chạy tiếp các bước chưa xong."
                                .to_string(),
                        )),
                        ..Default::default()
                    },
                )?;
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn create_run(&self, record: &RunRecord) -> Result<RunRecord, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let photos_json = serde_json::to_string(&record.custom_product_photos).unwrap_or_else(|_| "[]".into());
        let lock_json = record
            .product_lock
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        let src_forensics_json = record
            .source_forensics
            .as_ref()
            .and_then(|f| serde_json::to_string(f).ok());
        let out_forensics_json = record
            .output_forensics
            .as_ref()
            .and_then(|f| serde_json::to_string(f).ok());
        let cmp_forensics_json = record
            .forensics_comparison
            .as_ref()
            .and_then(|c| serde_json::to_string(c).ok());
        let lessons_json = serde_json::to_string(&record.lessons).unwrap_or_else(|_| "[]".into());
        let beats_json = serde_json::to_string(&record.narrative_beats).unwrap_or_else(|_| "[]".into());
        let qa2_json = record
            .qa2_result
            .as_ref()
            .and_then(|q| serde_json::to_string(q).ok());

        conn.execute(
            r#"
            INSERT INTO runs (
                id, source_url, source_video_path, source_duration_sec, source_language,
                contact_sheet_path, pinned_formula_id, learned_formula_id,
                character_mode, character_id, custom_product_photos_json,
                custom_product_note, extra_note, profile_name, flow_project_id,
                status, step, pause_at_step3, run_mode, video_model,
                output_mp4, output_srt, output_ass, product_lock_json,
                source_forensics_json, output_forensics_json, forensics_comparison_json,
                lessons_json, narrative_beats_json, qa_status, qa2_result_json,
                progress_message, exported, win_score_awarded, error,
                created_at, updated_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8,
                ?9, ?10, ?11,
                ?12, ?13, ?14, ?15,
                ?16, ?17, ?18, ?19, ?20,
                ?21, ?22, ?23, ?24,
                ?25, ?26, ?27,
                ?28, ?29, ?30, ?31,
                ?32, ?33, ?34, ?35,
                ?36, ?37
            )
            "#,
            params![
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
                photos_json,
                record.custom_product_note,
                record.extra_note,
                record.profile_name,
                record.flow_project_id,
                record.status,
                record.step,
                if record.pause_at_step3 { 1i64 } else { 0i64 },
                record.run_mode,
                record.video_model,
                record.output_mp4,
                record.output_srt,
                record.output_ass,
                lock_json,
                src_forensics_json,
                out_forensics_json,
                cmp_forensics_json,
                lessons_json,
                beats_json,
                record.qa_status,
                qa2_json,
                record.progress_message,
                if record.exported { 1i64 } else { 0i64 },
                record.win_score_awarded,
                record.error,
                record.created_at,
                record.updated_at,
            ],
        )
        .map_err(|e| format!("create_run failed: {e}"))?;
        Ok(record.clone())
    }

    pub fn get_run(&self, run_id: &str) -> Result<Option<RunRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.query_row("SELECT * FROM runs WHERE id = ?1", params![run_id], row_to_run)
            .optional()
            .map_err(|e| e.to_string())
    }

    pub fn update_run(&self, run_id: &str, patch: RunPatch) -> Result<RunRecord, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut current = conn
            .query_row("SELECT * FROM runs WHERE id = ?1", params![run_id], row_to_run)
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Run not found: {run_id}"))?;

        if let Some(v) = patch.source_video_path {
            current.source_video_path = v;
        }
        if let Some(v) = patch.source_duration_sec {
            current.source_duration_sec = v;
        }
        if let Some(v) = patch.source_language {
            current.source_language = v;
        }
        if let Some(v) = patch.contact_sheet_path {
            current.contact_sheet_path = v;
        }
        if let Some(v) = patch.learned_formula_id {
            current.learned_formula_id = v;
        }
        if let Some(v) = patch.flow_project_id {
            current.flow_project_id = v;
        }
        if let Some(v) = patch.status {
            current.status = v;
        }
        if let Some(v) = patch.step {
            current.step = v;
        }
        if let Some(v) = patch.output_mp4 {
            current.output_mp4 = v;
        }
        if let Some(v) = patch.output_srt {
            current.output_srt = v;
        }
        if let Some(v) = patch.output_ass {
            current.output_ass = v;
        }
        if let Some(v) = patch.product_lock {
            current.product_lock = v;
        }
        if let Some(v) = patch.source_forensics {
            current.source_forensics = v;
        }
        if let Some(v) = patch.output_forensics {
            current.output_forensics = v;
        }
        if let Some(v) = patch.forensics_comparison {
            current.forensics_comparison = v;
        }
        if let Some(v) = patch.lessons {
            current.lessons = v;
        }
        if let Some(v) = patch.narrative_beats {
            current.narrative_beats = v;
        }
        if let Some(v) = patch.qa_status {
            current.qa_status = v;
        }
        if let Some(v) = patch.qa2_result {
            current.qa2_result = v;
        }
        if let Some(v) = patch.progress_message {
            current.progress_message = v;
        }
        if let Some(v) = patch.exported {
            current.exported = v;
        }
        if let Some(v) = patch.win_score_awarded {
            current.win_score_awarded = v;
        }
        if let Some(v) = patch.error {
            current.error = v;
        }
        current.updated_at = utc_now_iso();

        let lock_json = current
            .product_lock
            .as_ref()
            .and_then(|p| serde_json::to_string(p).ok());
        let src_forensics_json = current
            .source_forensics
            .as_ref()
            .and_then(|f| serde_json::to_string(f).ok());
        let out_forensics_json = current
            .output_forensics
            .as_ref()
            .and_then(|f| serde_json::to_string(f).ok());
        let cmp_forensics_json = current
            .forensics_comparison
            .as_ref()
            .and_then(|c| serde_json::to_string(c).ok());
        let lessons_json = serde_json::to_string(&current.lessons).unwrap_or_else(|_| "[]".into());
        let beats_json = serde_json::to_string(&current.narrative_beats).unwrap_or_else(|_| "[]".into());
        let qa2_json = current
            .qa2_result
            .as_ref()
            .and_then(|q| serde_json::to_string(q).ok());

        conn.execute(
            r#"
            UPDATE runs SET
                source_video_path = ?1,
                source_duration_sec = ?2,
                source_language = ?3,
                contact_sheet_path = ?4,
                learned_formula_id = ?5,
                flow_project_id = ?6,
                status = ?7,
                step = ?8,
                output_mp4 = ?9,
                output_srt = ?10,
                output_ass = ?11,
                product_lock_json = ?12,
                source_forensics_json = ?13,
                output_forensics_json = ?14,
                forensics_comparison_json = ?15,
                lessons_json = ?16,
                narrative_beats_json = ?17,
                qa_status = ?18,
                qa2_result_json = ?19,
                progress_message = ?20,
                exported = ?21,
                win_score_awarded = ?22,
                error = ?23,
                updated_at = ?24
            WHERE id = ?25
            "#,
            params![
                current.source_video_path,
                current.source_duration_sec,
                current.source_language,
                current.contact_sheet_path,
                current.learned_formula_id,
                current.flow_project_id,
                current.status,
                current.step,
                current.output_mp4,
                current.output_srt,
                current.output_ass,
                lock_json,
                src_forensics_json,
                out_forensics_json,
                cmp_forensics_json,
                lessons_json,
                beats_json,
                current.qa_status,
                qa2_json,
                current.progress_message,
                if current.exported { 1i64 } else { 0i64 },
                current.win_score_awarded,
                current.error,
                current.updated_at,
                run_id,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(current)
    }

    pub fn list_recent_runs(&self, limit: i64) -> Result<Vec<RunRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut stmt = conn
            .prepare("SELECT * FROM runs ORDER BY created_at DESC, rowid DESC LIMIT ?1")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![limit], row_to_run)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn list_interrupted_runs(&self) -> Result<Vec<RunRecord>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM runs WHERE status IN ('queued', 'running', 'needs_frame_fix', 'paused_step3')
                 ORDER BY created_at DESC, rowid DESC",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], row_to_run).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn upsert_shots(&self, run_id: &str, shots: &[ShotSpec]) -> Result<(), String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        for shot in shots {
            let shot_id = shot.id.clone().unwrap_or_else(|| new_id("shot"));
            let qa1_json = shot
                .qa1_result
                .as_ref()
                .and_then(|q| serde_json::to_string(q).ok());
            conn.execute(
                r#"
                INSERT INTO shots (
                    id, run_id, shot_index, duration_sec, estimated_duration_sec,
                    beat_role, camera_angle, label_visible, script_vi, background_vi,
                    image_prompt_en, motion_prompt_en, resolution, frame_path, clip_path,
                    tts_path, qa1_json, qa1_retries, qa2_status, qa2_retries, status
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5,
                    ?6, ?7, ?8, ?9, ?10,
                    ?11, ?12, ?13, ?14, ?15,
                    ?16, ?17, ?18, ?19, ?20, ?21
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
                "#,
                params![
                    shot_id,
                    run_id,
                    shot.shot_index as i64,
                    shot.duration_sec,
                    shot.estimated_duration_sec,
                    shot.beat_role,
                    shot.camera_angle,
                    if shot.label_visible { 1i64 } else { 0i64 },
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
                ],
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn get_shots(&self, run_id: &str) -> Result<Vec<ShotSpec>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut stmt = conn
            .prepare("SELECT * FROM shots WHERE run_id = ?1 ORDER BY shot_index ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![run_id], row_to_shot)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn update_shot(
        &self,
        run_id: &str,
        shot_index: usize,
        patch: ShotPatch,
    ) -> Result<ShotSpec, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut current = conn
            .query_row(
                "SELECT * FROM shots WHERE run_id = ?1 AND shot_index = ?2",
                params![run_id, shot_index as i64],
                row_to_shot,
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("Shot not found: run_id={run_id}, shot_index={shot_index}"))?;

        if let Some(v) = patch.duration_sec {
            current.duration_sec = v;
        }
        if let Some(v) = patch.estimated_duration_sec {
            current.estimated_duration_sec = v;
        }
        if let Some(v) = patch.script_vi {
            current.script_vi = v;
        }
        if let Some(v) = patch.background_vi {
            current.background_vi = v;
        }
        if let Some(v) = patch.image_prompt_en {
            current.image_prompt_en = v;
        }
        if let Some(v) = patch.motion_prompt_en {
            current.motion_prompt_en = v;
        }
        if let Some(v) = patch.frame_path {
            current.frame_path = v;
        }
        if let Some(v) = patch.clip_path {
            current.clip_path = v;
        }
        if let Some(v) = patch.tts_path {
            current.tts_path = v;
        }
        if let Some(v) = patch.qa1_result {
            current.qa1_result = v;
        }
        if let Some(v) = patch.qa1_retries {
            current.qa1_retries = v;
        }
        if let Some(v) = patch.qa2_status {
            current.qa2_status = v;
        }
        if let Some(v) = patch.qa2_retries {
            current.qa2_retries = v;
        }
        if let Some(v) = patch.status {
            current.status = v;
        }

        let qa1_json = current
            .qa1_result
            .as_ref()
            .and_then(|q| serde_json::to_string(q).ok());

        conn.execute(
            r#"
            UPDATE shots SET
                duration_sec = ?1,
                estimated_duration_sec = ?2,
                script_vi = ?3,
                background_vi = ?4,
                image_prompt_en = ?5,
                motion_prompt_en = ?6,
                frame_path = ?7,
                clip_path = ?8,
                tts_path = ?9,
                qa1_json = ?10,
                qa1_retries = ?11,
                qa2_status = ?12,
                qa2_retries = ?13,
                status = ?14
            WHERE run_id = ?15 AND shot_index = ?16
            "#,
            params![
                current.duration_sec,
                current.estimated_duration_sec,
                current.script_vi,
                current.background_vi,
                current.image_prompt_en,
                current.motion_prompt_en,
                current.frame_path,
                current.clip_path,
                current.tts_path,
                qa1_json,
                current.qa1_retries,
                current.qa2_status,
                current.qa2_retries,
                current.status,
                run_id,
                shot_index as i64,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(current)
    }

    pub fn list_characters(&self) -> Result<Vec<CharacterProfile>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut stmt = conn
            .prepare("SELECT * FROM characters ORDER BY created_at ASC, rowid ASC")
            .map_err(|e| e.to_string())?;
        let rows = stmt.query_map([], row_to_character).map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn get_character(&self, char_id: &str) -> Result<Option<CharacterProfile>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.query_row(
            "SELECT * FROM characters WHERE id = ?1",
            params![char_id],
            row_to_character,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn create_character(&self, profile: &CharacterProfile) -> Result<CharacterProfile, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.execute(
            "INSERT INTO characters (id, name, face_path, body_path, voice_id, notes, source, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                profile.id,
                profile.name,
                profile.face_path,
                profile.body_path,
                profile.voice_id,
                profile.notes,
                profile.source,
                profile.created_at,
            ],
        )
        .map_err(|e| e.to_string())?;
        Ok(profile.clone())
    }

    pub fn delete_character(&self, char_id: &str) -> Result<bool, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let affected = conn
            .execute("DELETE FROM characters WHERE id = ?1", params![char_id])
            .map_err(|e| e.to_string())?;
        Ok(affected > 0)
    }

    pub fn upsert_trend_formula(&self, formula: &TrendFormula) -> Result<TrendFormula, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let norm_url = formula.source_url.trim();

        let existing_id: Option<String> = if !norm_url.is_empty() {
            conn.query_row(
                "SELECT id FROM trend_formulas WHERE source_url = ?1",
                params![norm_url],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
        } else {
            None
        }
        .or({
            conn.query_row(
                "SELECT id FROM trend_formulas WHERE id = ?1",
                params![formula.id],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
        });

        let target_id = if let Some(eid) = existing_id {
            let beat_json = serde_json::to_string(&formula.beat_map).unwrap_or_else(|_| "[]".into());
            let lessons_json = serde_json::to_string(&formula.lessons).unwrap_or_else(|_| "[]".into());
            let forensics_json = formula
                .forensics
                .as_ref()
                .and_then(|f| serde_json::to_string(f).ok());
            conn.execute(
                r#"
                UPDATE trend_formulas SET
                    category = ?1,
                    title = ?2,
                    hook_pattern = ?3,
                    pacing_sec_per_cut = ?4,
                    beat_map_json = ?5,
                    lessons_json = ?6,
                    why_it_works = ?7,
                    source_language = ?8,
                    duration_sec = ?9,
                    forensics_json = COALESCE(?10, forensics_json)
                WHERE id = ?11
                "#,
                params![
                    formula.category,
                    formula.title,
                    formula.hook_pattern,
                    formula.pacing_sec_per_cut,
                    beat_json,
                    lessons_json,
                    formula.why_it_works,
                    formula.source_language,
                    formula.duration_sec,
                    forensics_json,
                    eid,
                ],
            )
            .map_err(|e| e.to_string())?;
            eid
        } else {
            insert_formula_tx(&conn, formula)?;
            formula.id.clone()
        };

        conn.query_row(
            "SELECT * FROM trend_formulas WHERE id = ?1",
            params![target_id],
            row_to_formula,
        )
        .map_err(|e| e.to_string())
    }

    pub fn get_trend_formula(&self, formula_id: &str) -> Result<Option<TrendFormula>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.query_row(
            "SELECT * FROM trend_formulas WHERE id = ?1",
            params![formula_id],
            row_to_formula,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn list_trend_formulas(
        &self,
        category: Option<&str>,
        query: Option<&str>,
    ) -> Result<Vec<TrendFormula>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let cat_filter = category
            .map(str::trim)
            .filter(|c| !c.is_empty() && *c != "Tất cả");

        let mut results = if let Some(cat) = cat_filter {
            let mut stmt = conn
                .prepare(
                    "SELECT * FROM trend_formulas WHERE category = ?1
                     ORDER BY win_score DESC, qa_pass_first_try_count DESC, created_at DESC, rowid DESC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params![cat], row_to_formula)
                .map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        } else {
            let mut stmt = conn
                .prepare(
                    "SELECT * FROM trend_formulas
                     ORDER BY win_score DESC, qa_pass_first_try_count DESC, created_at DESC, rowid DESC",
                )
                .map_err(|e| e.to_string())?;
            let rows = stmt.query_map([], row_to_formula).map_err(|e| e.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
        };

        if let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) {
            let needle = q.to_lowercase();
            results.retain(|f| {
                f.title.to_lowercase().contains(&needle)
                    || f.hook_pattern.to_lowercase().contains(&needle)
                    || f.why_it_works.to_lowercase().contains(&needle)
                    || f.category.to_lowercase().contains(&needle)
                    || f.source_url.to_lowercase().contains(&needle)
            });
        }
        Ok(results)
    }

    pub fn get_top_formulas(&self, category: &str, limit: i64) -> Result<Vec<TrendFormula>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let mut stmt = conn
            .prepare(
                "SELECT * FROM trend_formulas WHERE category = ?1
                 ORDER BY win_score DESC, qa_pass_first_try_count DESC, created_at DESC, rowid DESC
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(params![category, limit], row_to_formula)
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }

    pub fn award_formula_score(
        &self,
        formula_id: &str,
        delta: i64,
        first_try_qa: bool,
    ) -> Result<(), String> {
        if delta == 0 && !first_try_qa {
            return Ok(());
        }
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        conn.execute(
            "UPDATE trend_formulas
             SET win_score = win_score + ?1,
                 qa_pass_first_try_count = qa_pass_first_try_count + ?2
             WHERE id = ?3",
            params![delta, if first_try_qa { 1i64 } else { 0i64 }, formula_id],
        )
        .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn add_or_bump_qa_rule(&self, rule: &QaFixRule) -> Result<QaFixRule, String> {
        let rule_text = rule.rule_en.trim();
        if rule_text.is_empty() {
            return Err("rule_en must not be blank".to_string());
        }
        let category = rule.category.trim();
        let failure_type = rule.failure_type.trim();
        let norm = rule_text.to_lowercase();

        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let existing: Option<(String, String)> = conn
            .query_row(
                "SELECT id, source_note FROM qa_fix_rules
                 WHERE category = ?1 AND failure_type = ?2 AND rule_en_norm = ?3",
                params![category, failure_type, norm],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;

        let target_id = if let Some((eid, prev_note)) = existing {
            let note = if prev_note.is_empty() {
                rule.source_note.clone()
            } else {
                prev_note
            };
            conn.execute(
                "UPDATE qa_fix_rules SET hit_count = hit_count + 1, source_note = ?1 WHERE id = ?2",
                params![note, eid],
            )
            .map_err(|e| e.to_string())?;
            eid
        } else {
            conn.execute(
                "INSERT INTO qa_fix_rules (
                    id, category, failure_type, rule_en, rule_en_norm,
                    source_note, enabled, hit_count, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    rule.id,
                    category,
                    failure_type,
                    rule_text,
                    norm,
                    rule.source_note,
                    if rule.enabled { 1i64 } else { 0i64 },
                    rule.hit_count.max(1),
                    rule.created_at,
                ],
            )
            .map_err(|e| e.to_string())?;
            rule.id.clone()
        };

        conn.query_row(
            "SELECT * FROM qa_fix_rules WHERE id = ?1",
            params![target_id],
            row_to_qa_rule,
        )
        .map_err(|e| e.to_string())
    }

    pub fn list_qa_rules(
        &self,
        category: Option<&str>,
        enabled_only: bool,
        limit: i64,
    ) -> Result<Vec<QaFixRule>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let cat_filter = category
            .map(str::trim)
            .filter(|c| !c.is_empty() && *c != "Tất cả");

        match (cat_filter, enabled_only) {
            (Some(cat), true) => {
                let mut stmt = conn
                    .prepare(
                        "SELECT * FROM qa_fix_rules WHERE category = ?1 AND enabled = 1
                         ORDER BY hit_count DESC, created_at DESC, rowid DESC LIMIT ?2",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![cat, limit], row_to_qa_rule)
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
            }
            (Some(cat), false) => {
                let mut stmt = conn
                    .prepare(
                        "SELECT * FROM qa_fix_rules WHERE category = ?1
                         ORDER BY hit_count DESC, created_at DESC, rowid DESC LIMIT ?2",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![cat, limit], row_to_qa_rule)
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
            }
            (None, true) => {
                let mut stmt = conn
                    .prepare(
                        "SELECT * FROM qa_fix_rules WHERE enabled = 1
                         ORDER BY hit_count DESC, created_at DESC, rowid DESC LIMIT ?1",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![limit], row_to_qa_rule)
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
            }
            (None, false) => {
                let mut stmt = conn
                    .prepare(
                        "SELECT * FROM qa_fix_rules
                         ORDER BY hit_count DESC, created_at DESC, rowid DESC LIMIT ?1",
                    )
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map(params![limit], row_to_qa_rule)
                    .map_err(|e| e.to_string())?;
                rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
            }
        }
    }

    pub fn toggle_qa_rule(&self, rule_id: &str, enabled: bool) -> Result<Option<QaFixRule>, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let affected = conn
            .execute(
                "UPDATE qa_fix_rules SET enabled = ?1 WHERE id = ?2",
                params![if enabled { 1i64 } else { 0i64 }, rule_id],
            )
            .map_err(|e| e.to_string())?;
        if affected == 0 {
            return Ok(None);
        }
        conn.query_row(
            "SELECT * FROM qa_fix_rules WHERE id = ?1",
            params![rule_id],
            row_to_qa_rule,
        )
        .optional()
        .map_err(|e| e.to_string())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM settings WHERE key = 'app_settings'",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match raw {
            None => Ok(AppSettings::default()),
            Some(s) => serde_json::from_str(&s).map_err(|e| format!("Invalid settings JSON: {e}")),
        }
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<AppSettings, String> {
        let conn = self.conn.lock().map_err(|_| "DB mutex poisoned")?;
        let json_str = serde_json::to_string(settings).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO settings (key, value_json) VALUES ('app_settings', ?1)
             ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
            params![json_str],
        )
        .map_err(|e| e.to_string())?;
        Ok(settings.clone())
    }
}

fn ensure_column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
    sql_type: &str,
) -> Result<(), String> {
    let allowed = matches!(
        (table, column, sql_type),
        ("runs", "source_forensics_json", "TEXT")
            | ("runs", "output_forensics_json", "TEXT")
            | ("runs", "forensics_comparison_json", "TEXT")
            | ("trend_formulas", "forensics_json", "TEXT")
    );
    if !allowed {
        return Err(format!(
            "Disallowed migration column: {table}.{column} ({sql_type})"
        ));
    }
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(|e| format!("PRAGMA table_info({table}) failed: {e}"))?;
    let exists = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("PRAGMA query failed: {e}"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("PRAGMA row read failed: {e}"))?
        .iter()
        .any(|name| name == column);
    if !exists {
        conn.execute(
            &format!("ALTER TABLE {table} ADD COLUMN {column} {sql_type}"),
            [],
        )
        .map_err(|e| format!("ALTER TABLE {table} ADD COLUMN {column} failed: {e}"))?;
    }
    Ok(())
}

fn insert_formula_tx(conn: &Connection, formula: &TrendFormula) -> Result<(), String> {
    let beat_json = serde_json::to_string(&formula.beat_map).unwrap_or_else(|_| "[]".into());
    let lessons_json = serde_json::to_string(&formula.lessons).unwrap_or_else(|_| "[]".into());
    let forensics_json = formula
        .forensics
        .as_ref()
        .and_then(|f| serde_json::to_string(f).ok());
    conn.execute(
        r#"
        INSERT INTO trend_formulas (
            id, source_url, category, title, hook_pattern, pacing_sec_per_cut,
            beat_map_json, lessons_json, why_it_works, source_language,
            duration_sec, win_score, usage_count, qa_pass_first_try_count, forensics_json, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
        "#,
        params![
            formula.id,
            formula.source_url.trim(),
            formula.category,
            formula.title,
            formula.hook_pattern,
            formula.pacing_sec_per_cut,
            beat_json,
            lessons_json,
            formula.why_it_works,
            formula.source_language,
            formula.duration_sec,
            formula.win_score,
            formula.usage_count,
            formula.qa_pass_first_try_count,
            forensics_json,
            formula.created_at,
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

fn row_to_run(row: &Row<'_>) -> rusqlite::Result<RunRecord> {
    let photos_str: String = row.get("custom_product_photos_json")?;
    let lock_str: Option<String> = row.get("product_lock_json")?;
    let src_forensics_str: Option<String> = row.get("source_forensics_json")?;
    let out_forensics_str: Option<String> = row.get("output_forensics_json")?;
    let cmp_forensics_str: Option<String> = row.get("forensics_comparison_json")?;
    let lessons_str: String = row.get("lessons_json")?;
    let beats_str: String = row.get("narrative_beats_json")?;
    let qa2_str: Option<String> = row.get("qa2_result_json")?;
    let pause_int: i64 = row.get("pause_at_step3")?;
    let exported_int: i64 = row.get("exported")?;

    Ok(RunRecord {
        id: row.get("id")?,
        source_url: row.get("source_url")?,
        source_video_path: row.get("source_video_path")?,
        source_duration_sec: row.get("source_duration_sec")?,
        source_language: row.get("source_language")?,
        contact_sheet_path: row.get("contact_sheet_path")?,
        pinned_formula_id: row.get("pinned_formula_id")?,
        learned_formula_id: row.get("learned_formula_id")?,
        character_mode: row.get("character_mode")?,
        character_id: row.get("character_id")?,
        custom_product_photos: serde_json::from_str(&photos_str).unwrap_or_default(),
        custom_product_note: row.get("custom_product_note")?,
        extra_note: row.get("extra_note")?,
        profile_name: row.get("profile_name")?,
        flow_project_id: row.get("flow_project_id")?,
        status: row.get("status")?,
        step: row.get("step")?,
        pause_at_step3: pause_int != 0,
        run_mode: row.get("run_mode")?,
        video_model: row.get("video_model")?,
        output_mp4: row.get("output_mp4")?,
        output_srt: row.get("output_srt")?,
        output_ass: row.get("output_ass")?,
        product_lock: lock_str.and_then(|s| serde_json::from_str(&s).ok()),
        source_forensics: src_forensics_str.and_then(|s| serde_json::from_str(&s).ok()),
        output_forensics: out_forensics_str.and_then(|s| serde_json::from_str(&s).ok()),
        forensics_comparison: cmp_forensics_str.and_then(|s| serde_json::from_str(&s).ok()),
        lessons: serde_json::from_str(&lessons_str).unwrap_or_default(),
        narrative_beats: serde_json::from_str(&beats_str).unwrap_or_default(),
        qa_status: row.get("qa_status")?,
        qa2_result: qa2_str.and_then(|s| serde_json::from_str(&s).ok()),
        progress_message: row.get("progress_message")?,
        exported: exported_int != 0,
        win_score_awarded: row.get("win_score_awarded")?,
        error: row.get("error")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn row_to_shot(row: &Row<'_>) -> rusqlite::Result<ShotSpec> {
    let idx: i64 = row.get("shot_index")?;
    let lv: i64 = row.get("label_visible")?;
    let qa1_str: Option<String> = row.get("qa1_json")?;
    Ok(ShotSpec {
        id: row.get("id")?,
        run_id: row.get("run_id")?,
        shot_index: idx.max(0) as usize,
        duration_sec: row.get("duration_sec")?,
        estimated_duration_sec: row.get("estimated_duration_sec")?,
        beat_role: row.get("beat_role")?,
        camera_angle: row.get("camera_angle")?,
        label_visible: lv != 0,
        script_vi: row.get("script_vi")?,
        background_vi: row.get("background_vi")?,
        image_prompt_en: row.get("image_prompt_en")?,
        motion_prompt_en: row.get("motion_prompt_en")?,
        resolution: row.get("resolution")?,
        frame_path: row.get("frame_path")?,
        clip_path: row.get("clip_path")?,
        tts_path: row.get("tts_path")?,
        qa1_result: qa1_str.and_then(|s| serde_json::from_str(&s).ok()),
        qa1_retries: row.get("qa1_retries")?,
        qa2_status: row.get("qa2_status")?,
        qa2_retries: row.get("qa2_retries")?,
        status: row.get("status")?,
    })
}

fn row_to_character(row: &Row<'_>) -> rusqlite::Result<CharacterProfile> {
    Ok(CharacterProfile {
        id: row.get("id")?,
        name: row.get("name")?,
        face_path: row.get("face_path")?,
        body_path: row.get("body_path")?,
        voice_id: row.get("voice_id")?,
        notes: row.get("notes")?,
        source: row.get("source")?,
        created_at: row.get("created_at")?,
    })
}

fn row_to_formula(row: &Row<'_>) -> rusqlite::Result<TrendFormula> {
    let beat_str: String = row.get("beat_map_json")?;
    let lessons_str: String = row.get("lessons_json")?;
    let forensics_str: Option<String> = row.get("forensics_json")?;
    Ok(TrendFormula {
        id: row.get("id")?,
        source_url: row.get("source_url")?,
        category: row.get("category")?,
        title: row.get("title")?,
        hook_pattern: row.get("hook_pattern")?,
        pacing_sec_per_cut: row.get("pacing_sec_per_cut")?,
        beat_map: serde_json::from_str(&beat_str).unwrap_or_default(),
        lessons: serde_json::from_str(&lessons_str).unwrap_or_default(),
        why_it_works: row.get("why_it_works")?,
        source_language: row.get("source_language")?,
        duration_sec: row.get("duration_sec")?,
        win_score: row.get("win_score")?,
        usage_count: row.get("usage_count")?,
        qa_pass_first_try_count: row.get("qa_pass_first_try_count")?,
        created_at: row.get("created_at")?,
        forensics: forensics_str.and_then(|s| serde_json::from_str(&s).ok()),
    })
}

fn row_to_qa_rule(row: &Row<'_>) -> rusqlite::Result<QaFixRule> {
    let en_int: i64 = row.get("enabled")?;
    Ok(QaFixRule {
        id: row.get("id")?,
        category: row.get("category")?,
        failure_type: row.get("failure_type")?,
        rule_en: row.get("rule_en")?,
        source_note: row.get("source_note")?,
        enabled: en_int != 0,
        hit_count: row.get("hit_count")?,
        created_at: row.get("created_at")?,
    })
}

fn starter_formulas() -> Vec<TrendFormula> {
    let now = utc_now_iso();
    vec![
        TrendFormula {
            id: "frm_seed_beauty".to_string(),
            source_url: "seed://videolab/my-pham-serum-hook-3s".to_string(),
            category: "Mỹ phẩm".to_string(),
            title: "Cận cảnh kết cấu + câu hỏi ngắn 3 giây".to_string(),
            hook_pattern: "Mở đầu tay cầm chai đối diện ống kính, hỏi đúng 1 vấn đề da phổ biến".to_string(),
            pacing_sec_per_cut: 3.8,
            beat_map: vec![
                NarrativeBeat {
                    window_label: "0–3s".to_string(),
                    start_sec: 0.0,
                    end_sec: 3.0,
                    role: "Hook".to_string(),
                    summary_vi: "Cận cảnh sản phẩm trong tay dưới ánh nắng sớm, mở câu hỏi ngắn.".to_string(),
                    camera_note: "POV cận, nền bàn sáng gọn".to_string(),
                },
                NarrativeBeat {
                    window_label: "3–8s".to_string(),
                    start_sec: 3.0,
                    end_sec: 8.0,
                    role: "Texture".to_string(),
                    summary_vi: "Quay giọt kết cấu trên mu bàn tay, nhấn cảm giác thấm nhẹ tự nhiên.".to_string(),
                    camera_note: "Macro 45 độ, chuyển động chậm".to_string(),
                },
                NarrativeBeat {
                    window_label: "8–14s".to_string(),
                    start_sec: 8.0,
                    end_sec: 14.0,
                    role: "Label".to_string(),
                    summary_vi: "Giữ thẳng nhãn mặt trước rõ chữ để người xem kiểm chứng thông tin.".to_string(),
                    camera_note: "Chính diện ổn định".to_string(),
                },
                NarrativeBeat {
                    window_label: "14–19s".to_string(),
                    start_sec: 14.0,
                    end_sec: 19.0,
                    role: "CTA".to_string(),
                    summary_vi: "Gợi ý xem chi tiết thành phần và lựa chọn dung tích trong giỏ hàng.".to_string(),
                    camera_note: "Đặt cạnh vật chuẩn tỷ lệ".to_string(),
                },
            ],
            lessons: vec![
                LessonCard {
                    title: "Hook trực diện không vòng vo".to_string(),
                    category: "Hook".to_string(),
                    insight_vi: "Đưa sản phẩm rõ nét ngay khung hình đầu giúp giảm lướt qua trong 2 giây.".to_string(),
                    takeaway_vi: "Mở cảnh 1 bằng tay cầm chính diện và 1 câu ngắn dưới 10 chữ.".to_string(),
                },
                LessonCard {
                    title: "Nhịp cắt đều 3.5–4.5 giây".to_string(),
                    category: "Nhịp cắt".to_string(),
                    insight_vi: "Mỗi cảnh đổi một góc quay khác nhau giữ cảm giác tự nhiên kiểu UGC.".to_string(),
                    takeaway_vi: "Xen kẽ góc cận nhãn và góc thử kết cấu trên mu bàn tay.".to_string(),
                },
                LessonCard {
                    title: "Tỷ lệ bàn tay tạo độ tin cậy".to_string(),
                    category: "Khung hình".to_string(),
                    insight_vi: "Người xem hình dung đúng kích thước thật khi sản phẩm nằm gọn trong lòng bàn tay.".to_string(),
                    takeaway_vi: "Luôn giữ tỷ lệ sản phẩm nhất quán giữa các cảnh.".to_string(),
                },
                LessonCard {
                    title: "CTA an toàn chính sách".to_string(),
                    category: "CTA an toàn".to_string(),
                    insight_vi: "Chia sẻ trải nghiệm cá nhân mềm mại thay vì cam kết tuyệt đối.".to_string(),
                    takeaway_vi: "Mời người xem tự đối chiếu nhãn và bấm giỏ hàng tham khảo.".to_string(),
                },
            ],
            why_it_works: "Kết hợp góc tay cầm chân thực, nhịp cắt gọn và lời thoại chia sẻ trải nghiệm tự nhiên nên giữ chân tốt mà vẫn an toàn chính sách TikTok Shop.".to_string(),
            source_language: "vi".to_string(),
            duration_sec: 19.0,
            win_score: 4,
            usage_count: 3,
            qa_pass_first_try_count: 2,
            created_at: now.clone(),
            forensics: None,
        },
        TrendFormula {
            id: "frm_seed_home".to_string(),
            source_url: "seed://videolab/gia-dung-truoc-sau".to_string(),
            category: "Gia dụng".to_string(),
            title: "Sắp xếp góc bếp trước/sau 4 nhịp gọn".to_string(),
            hook_pattern: "Cho thấy sự bừa bộn nhẹ ở giây đầu rồi chuyển thẳng sang thao tác gọn gàng".to_string(),
            pacing_sec_per_cut: 4.2,
            beat_map: vec![
                NarrativeBeat {
                    window_label: "0–3s".to_string(),
                    start_sec: 0.0,
                    end_sec: 3.0,
                    role: "Hook".to_string(),
                    summary_vi: "Cảnh góc bàn bừa nhẹ và câu mở gợi sự đồng cảm.".to_string(),
                    camera_note: "Trung cảnh cố định".to_string(),
                },
                NarrativeBeat {
                    window_label: "3–9s".to_string(),
                    start_sec: 3.0,
                    end_sec: 9.0,
                    role: "Action".to_string(),
                    summary_vi: "Đặt sản phẩm vào đúng vị trí sử dụng, quay thao tác 1 tay rõ ràng.".to_string(),
                    camera_note: "Cận thao tác tay".to_string(),
                },
                NarrativeBeat {
                    window_label: "9–15s".to_string(),
                    start_sec: 9.0,
                    end_sec: 15.0,
                    role: "Detail".to_string(),
                    summary_vi: "Soi chất liệu bề mặt, đường hoàn thiện và kích thước cạnh vật quen thuộc.".to_string(),
                    camera_note: "Lia nhẹ ngang mặt bàn".to_string(),
                },
                NarrativeBeat {
                    window_label: "15–20s".to_string(),
                    start_sec: 15.0,
                    end_sec: 20.0,
                    role: "CTA".to_string(),
                    summary_vi: "Toàn cảnh góc bếp ngăn nắp sau khi sắp xếp, nhắc xem kích thước ở giỏ.".to_string(),
                    camera_note: "Toàn cảnh thoáng vùng đáy".to_string(),
                },
            ],
            lessons: vec![
                LessonCard {
                    title: "Chuyển trạng thái dễ hiểu ngay".to_string(),
                    category: "Hook".to_string(),
                    insight_vi: "Sự tương phản trước/sau trực quan kể chuyện nhanh hơn lời quảng cáo.".to_string(),
                    takeaway_vi: "Giữ cùng 1 góc máy giữa cảnh mở và cảnh hoàn thiện.".to_string(),
                },
                LessonCard {
                    title: "Chứng minh kích thước thật".to_string(),
                    category: "Khung hình".to_string(),
                    insight_vi: "Đồ gia dụng dễ gây hiểu nhầm kích cỡ nếu chụp cô lập trên nền trắng.".to_string(),
                    takeaway_vi: "Luôn đặt cạnh ly nước, kệ bếp hoặc bàn tay để neo tỷ lệ.".to_string(),
                },
                LessonCard {
                    title: "Nhấn thao tác 1 tay".to_string(),
                    category: "Nhịp cắt".to_string(),
                    insight_vi: "Thao tác mở nắp, gài khóa gọn gàng giúp người xem thấy tiện ngay.".to_string(),
                    takeaway_vi: "Dành hẳn cảnh 2 cho đúng 1 chuyển động đơn giản.".to_string(),
                },
                LessonCard {
                    title: "Không thổi phồng công dụng".to_string(),
                    category: "CTA an toàn".to_string(),
                    insight_vi: "Nêu đúng công năng nhìn thấy và vật liệu trên bao bì.".to_string(),
                    takeaway_vi: "Nhắc người xem đo lại kích thước góc bếp trước khi chọn.".to_string(),
                },
            ],
            why_it_works: "Tối giản câu chữ, tập trung vào tương phản không gian và thao tác thực tế nên phù hợp với video gia dụng không cần lộ mặt.".to_string(),
            source_language: "vi".to_string(),
            duration_sec: 20.0,
            win_score: 3,
            usage_count: 2,
            qa_pass_first_try_count: 2,
            created_at: now.clone(),
            forensics: None,
        },
        TrendFormula {
            id: "frm_seed_fashion".to_string(),
            source_url: "seed://videolab/thoi-trang-phoi-do-3-goc".to_string(),
            category: "Thời trang".to_string(),
            title: "Cận chất vải + form dáng 3 góc chuyển nhanh".to_string(),
            hook_pattern: "Kéo nhẹ chất vải dưới ánh sáng tự nhiên trước khi chuyển sang tổng thể form".to_string(),
            pacing_sec_per_cut: 3.5,
            beat_map: vec![
                NarrativeBeat {
                    window_label: "0–3s".to_string(),
                    start_sec: 0.0,
                    end_sec: 3.0,
                    role: "Hook".to_string(),
                    summary_vi: "Cận bề mặt vải và đường may rõ nét dưới ánh sáng cửa sổ.".to_string(),
                    camera_note: "Macro chuyển nhẹ".to_string(),
                },
                NarrativeBeat {
                    window_label: "3–8s".to_string(),
                    start_sec: 3.0,
                    end_sec: 8.0,
                    role: "Detail".to_string(),
                    summary_vi: "Đặt phụ kiện/trang phục trên nền trung tính để giữ nguyên tông màu thật.".to_string(),
                    camera_note: "Top-down phẳng".to_string(),
                },
                NarrativeBeat {
                    window_label: "8–14s".to_string(),
                    start_sec: 8.0,
                    end_sec: 14.0,
                    role: "Fit".to_string(),
                    summary_vi: "Chuyển sang góc phối sẵn 1 bộ đơn giản dễ ứng dụng hàng ngày.".to_string(),
                    camera_note: "Trung cảnh 9:16 sạch nền".to_string(),
                },
                NarrativeBeat {
                    window_label: "14–18s".to_string(),
                    start_sec: 14.0,
                    end_sec: 18.0,
                    role: "CTA".to_string(),
                    summary_vi: "Gợi ý xem bảng màu và số đo chi tiết ngay bên dưới giỏ hàng.".to_string(),
                    camera_note: "Tĩnh, chừa vùng phụ đề".to_string(),
                },
            ],
            lessons: vec![
                LessonCard {
                    title: "Chân thực màu sắc dưới nắng nhẹ".to_string(),
                    category: "Khung hình".to_string(),
                    insight_vi: "Tông màu chuẩn giúp giảm tỷ lệ hoàn hàng do khác ảnh mô tả.".to_string(),
                    takeaway_vi: "Ưu tiên ánh sáng tự nhiên ban ngày, tránh filter đổi màu.".to_string(),
                },
                LessonCard {
                    title: "Soi chất liệu ngay 3 giây đầu".to_string(),
                    category: "Hook".to_string(),
                    insight_vi: "Khách mua thời trang quan tâm độ đứng form và độ dày vải đầu tiên.".to_string(),
                    takeaway_vi: "Mở bằng cận bề mặt vải hoặc chi tiết khuy/đường may.".to_string(),
                },
                LessonCard {
                    title: "Gợi ý phối đồ thực tế".to_string(),
                    category: "Nhịp cắt".to_string(),
                    insight_vi: "Cho thấy cách mặc cùng đồ cơ bản tăng động lực thêm vào giỏ.".to_string(),
                    takeaway_vi: "Giữ bảng màu nền tối giản để nổi bật sản phẩm.".to_string(),
                },
                LessonCard {
                    title: "Nhắc đối chiếu số đo".to_string(),
                    category: "CTA an toàn".to_string(),
                    insight_vi: "Lời khuyên xem bảng size tạo cảm giác tư vấn trung thực.".to_string(),
                    takeaway_vi: "Không cam kết hợp mọi dáng người hay mặc bao gầy.".to_string(),
                },
            ],
            why_it_works: "Cân bằng giữa nhịp chuyển góc nhanh và độ trung thực về màu sắc/chất liệu giúp tăng tỷ lệ xem hết video và hạn chế rủi ro khiếu nại sản phẩm.".to_string(),
            source_language: "vi".to_string(),
            duration_sec: 18.0,
            win_score: 2,
            usage_count: 1,
            qa_pass_first_try_count: 1,
            created_at: now,
            forensics: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_db_seeds_and_crud_operations() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Database::open(
            tmp.path().join("videolab.db"),
            Some(tmp.path().join("characters")),
            true,
        )
        .unwrap();

        let chars = db.list_characters().unwrap();
        assert_eq!(chars.len(), 3);
        assert!(Path::new(&chars[0].face_path).is_file());

        let formulas = db.list_trend_formulas(None, Some("serum")).unwrap();
        assert_eq!(formulas.len(), 1);
        assert_eq!(formulas[0].id, "frm_seed_beauty");

        let mut run = RunRecord::default();
        run.source_url = "https://www.tiktok.com/@user/video/123456".to_string();
        db.create_run(&run).unwrap();

        let mut shot0 = ShotSpec::new(0);
        shot0.script_vi = "Test câu 1".to_string();
        db.upsert_shots(&run.id, &[shot0]).unwrap();

        let loaded_shots = db.get_shots(&run.id).unwrap();
        assert_eq!(loaded_shots.len(), 1);
        assert_eq!(loaded_shots[0].script_vi, "Test câu 1");

        let rule = QaFixRule {
            id: new_id("rule"),
            category: "Mỹ phẩm".to_string(),
            failure_type: "scale_accuracy".to_string(),
            rule_en: "Keep bottle height 0.55x hand palm".to_string(),
            source_note: "test".to_string(),
            enabled: true,
            hit_count: 1,
            created_at: utc_now_iso(),
        };
        let r1 = db.add_or_bump_qa_rule(&rule).unwrap();
        let r2 = db.add_or_bump_qa_rule(&rule).unwrap();
        assert_eq!(r1.id, r2.id);
        assert_eq!(r2.hit_count, 2);
    }

    fn sample_forensics_report(duration_sec: f64) -> crate::models::VideoForensicsReport {
        use std::collections::HashMap;
        use videolab_forensics::{
            CameraMotionKind, CameraTrajectory, ForensicShot, MotionRegime, ProductionGuess,
            ProductionKind, SpatialMetrics, TransitionKind,
        };

        let mut transition_counts = HashMap::new();
        transition_counts.insert("start".to_string(), 1usize);
        crate::models::VideoForensicsReport {
            schema_version: 1,
            duration_sec,
            width: 1080,
            height: 1920,
            fps: 30.0,
            has_audio: false,
            truncated: false,
            shots: vec![ForensicShot {
                shot_index: 0,
                start_sec: 0.0,
                end_sec: duration_sec,
                duration_sec,
                transition_in: TransitionKind::Start,
                camera: CameraTrajectory {
                    kind: CameraMotionKind::Static,
                    net_zoom_pct: 0.0,
                    pan_x_pct: 0.0,
                    pan_y_pct: 0.0,
                    stability_score: 0.95,
                },
                motion_regime: MotionRegime::AnchoredPose,
                dup_frame_ratio: 0.05,
                spatial: SpatialMetrics {
                    sharpness: 120.0,
                    noise_sigma: 1.5,
                    flat_ratio: 0.2,
                    palette95: 32,
                    saturation: 0.45,
                    safe_zone_clean_score: 0.9,
                },
                has_speech: false,
                rms_dbfs: None,
                peak_frame_sec: duration_sec * 0.5,
                spoken_text: None,
            }],
            avg_shot_sec: duration_sec,
            transition_counts,
            production_guess: ProductionGuess {
                kind: ProductionKind::LiveAction,
                confidence: 0.85,
                evidence_vi: vec!["Chuyển động tự nhiên".to_string()],
            },
            audio: None,
            candidate_frames: Vec::new(),
            analysis_ms: 42,
            warnings: Vec::new(),
        }
    }

    fn sample_comparison_report() -> crate::models::RemakeComparisonReport {
        use videolab_forensics::ComparedAgainst;
        crate::models::RemakeComparisonReport {
            compared_against: ComparedAgainst::SourceVideo,
            overall_match_score: 91,
            pacing_score: 90,
            camera_motion_score: 92,
            audio_score: None,
            source_avg_shot_sec: 4.0,
            output_avg_shot_sec: 4.2,
            source_bpm: None,
            output_bpm: None,
            source_speech_ratio: None,
            output_speech_ratio: None,
            shot_rows: Vec::new(),
            anomalies: Vec::new(),
            output_transcript: None,
        }
    }

    #[test]
    fn test_legacy_sqlite_schema_migrates_forensics_columns() {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("legacy.db");

        // Exact pre-forensics v0.2.0 DDL for runs and trend_formulas (no *_forensics*_json columns).
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE runs (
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

                CREATE TABLE trend_formulas (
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

                INSERT INTO runs (id, source_url, created_at, updated_at)
                VALUES ('run_legacy', 'https://www.tiktok.com/@a/video/1', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');

                INSERT INTO trend_formulas (id, source_url, title, created_at)
                VALUES ('frm_legacy', 'https://www.tiktok.com/@a/video/1', 'Legacy formula', '2026-01-01T00:00:00Z');
                "#,
            )
            .unwrap();
        }

        let src_report = sample_forensics_report(4.0);
        let out_report = sample_forensics_report(4.2);
        let cmp_report = sample_comparison_report();

        {
            let db = Database::open(&db_path, None, false).unwrap();
            let run = db.get_run("run_legacy").unwrap().unwrap();
            assert!(run.source_forensics.is_none());
            assert!(run.output_forensics.is_none());
            assert!(run.forensics_comparison.is_none());

            let mut formula = db.get_trend_formula("frm_legacy").unwrap().unwrap();
            assert!(formula.forensics.is_none());

            db.update_run(
                "run_legacy",
                RunPatch {
                    source_forensics: Some(Some(src_report.clone())),
                    output_forensics: Some(Some(out_report.clone())),
                    forensics_comparison: Some(Some(cmp_report.clone())),
                    ..Default::default()
                },
            )
            .unwrap();

            // Partial patch with None must preserve existing forensics columns.
            db.update_run(
                "run_legacy",
                RunPatch {
                    progress_message: Some("updated".to_string()),
                    ..Default::default()
                },
            )
            .unwrap();

            formula.forensics = Some(src_report.clone());
            let saved = db.upsert_trend_formula(&formula).unwrap();
            assert_eq!(saved.forensics.as_ref(), Some(&src_report));
        }

        // Re-open to verify migration is idempotent and values round-trip cleanly.
        let db = Database::open(&db_path, None, false).unwrap();
        let run = db.get_run("run_legacy").unwrap().unwrap();
        assert_eq!(run.source_forensics.as_ref(), Some(&src_report));
        assert_eq!(run.output_forensics.as_ref(), Some(&out_report));
        assert_eq!(run.forensics_comparison.as_ref(), Some(&cmp_report));

        let mut formula_without_forensics = db.get_trend_formula("frm_legacy").unwrap().unwrap();
        assert_eq!(formula_without_forensics.forensics.as_ref(), Some(&src_report));

        formula_without_forensics.title = "Updated title".to_string();
        formula_without_forensics.forensics = None;
        let preserved = db.upsert_trend_formula(&formula_without_forensics).unwrap();
        assert_eq!(preserved.title, "Updated title");
        assert_eq!(
            preserved.forensics.as_ref(),
            Some(&src_report),
            "upsert_trend_formula with forensics: None must preserve existing forensics_json"
        );
    }
}
