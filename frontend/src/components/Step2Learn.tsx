import { useEffect, useState } from 'react';
import { resolveApiUrl } from '../api/client';
import type { LessonCard, NarrativeBeat, RunDetail } from '../types';
import { ForensicsDetailDialog } from './ForensicsDetailDialog';
import { ArrowRightIcon, CheckCircleIcon } from './Icons';

interface Step2LearnProps {
  run: RunDetail;
  onGoToStep3: () => void;
  onOpenLibrary: () => void;
}

const DEFAULT_FALLBACK_BEATS: NarrativeBeat[] = [
  { window_label: '0–3s', start_sec: 0, end_sec: 3, role: 'hook', summary_vi: 'Đang phân tích Hook mở đầu...', camera_note: '' },
  { window_label: '3–8s', start_sec: 3, end_sec: 8, role: 'problem', summary_vi: 'Đang tách nhịp giữ chân...', camera_note: '' },
  { window_label: '8–14s', start_sec: 8, end_sec: 14, role: 'demo', summary_vi: 'Đang nhận diện cảnh demo...', camera_note: '' },
  { window_label: '14–20s', start_sec: 14, end_sec: 20, role: 'cta', summary_vi: 'Đang rút CTA an toàn...', camera_note: '' },
];

export function Step2Learn({ run, onGoToStep3, onOpenLibrary }: Step2LearnProps) {
  const [selectedBeatIdx, setSelectedBeatIdx] = useState(0);
  const [showForensics, setShowForensics] = useState(false);

  useEffect(() => {
    setShowForensics(false);
  }, [run.id]);

  const beats = run.narrative_beats.length > 0 ? run.narrative_beats.slice(0, 4) : DEFAULT_FALLBACK_BEATS;
  const activeBeat = beats[Math.min(selectedBeatIdx, beats.length - 1)];
  const lessons: LessonCard[] = run.lessons.slice(0, 4);

  const trackADone = lessons.length > 0 || Boolean(run.learned_formula_id) || Boolean(run.pinned_formula_id);
  const trackBDone = Boolean(run.product_lock) && run.shots.length > 0;

  const progressPct = (() => {
    if (run.step >= 4 && !run.active) return 100;
    if (run.step === 3) return 75;
    if (trackADone && trackBDone) return 60;
    if (trackADone || trackBDone) return 42;
    return 24;
  })();

  const statusTone = run.status === 'failed'
    ? 'pill-red'
    : trackADone && trackBDone
      ? 'pill-green'
      : 'pill-tint';

  const detectedLang = (
    run.source_language ||
    run.source_forensics?.audio?.transcript?.detected_language ||
    ''
  ).trim();
  const hasTranscriptOk = run.source_forensics?.audio?.transcript?.status === 'ok';

  return (
    <section className="step2-wrap" aria-label="Học và lập kịch bản song song">
      <div className="status-ribbon">
        <div className="status-ribbon-left">
          <div style={{ flex: 1, minWidth: 160, display: 'flex', flexDirection: 'column', gap: 5 }}>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
              <span className={`pill ${statusTone}`}>
                {run.status === 'failed' ? 'Lỗi' : run.active ? 'Đang xử lý' : 'Hoàn tất phân tích'}
              </span>
              <span style={{ fontSize: 12.5, fontWeight: 500, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {run.progress_message || 'Đang phân tích video mẫu và lập kịch bản song song...'}
              </span>
            </div>
            <div className="progress-track" aria-hidden="true">
              <div className="progress-fill" style={{ width: `${progressPct}%` }} />
            </div>
          </div>

          <div className="track-badges">
            <span className={`pill ${trackADone ? 'pill-green' : 'pill-neutral'}`}>
              {trackADone && <CheckCircleIcon size={12} />}
              <span>Luồng A: Vừa học vừa làm</span>
            </span>
            <span className={`pill ${trackBDone ? 'pill-green' : 'pill-neutral'}`}>
              {trackBDone && <CheckCircleIcon size={12} />}
              <span>Luồng B: Khóa SP &amp; Kịch bản</span>
            </span>
          </div>
        </div>

        <button
          type="button"
          className="btn-primary"
          onClick={onGoToStep3}
          disabled={run.shots.length === 0 && !trackBDone}
        >
          <span>Sang Bước 3: Bảng cảnh</span>
          <ArrowRightIcon size={14} />
        </button>
      </div>

      {run.error && run.status === 'failed' && (
        <div className="banner banner-red" role="alert">
          <span>{run.error}</span>
        </div>
      )}

      <div className="step2-grid">
        <div className="source-panel">
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
            <span style={{ fontSize: 12.5, fontWeight: 600 }}>Video mẫu đang học</span>
            <span className="mono tabular-nums" style={{ fontSize: 11.5, color: 'var(--ink-secondary)' }}>
              {run.source_duration_sec > 0 ? `${Math.round(run.source_duration_sec)}s` : '—'}
              {detectedLang ? ` · ${detectedLang.toUpperCase()}` : ''}
            </span>
          </div>

          <div className="source-frame">
            {run.contact_sheet_url ? (
              <img src={resolveApiUrl(run.contact_sheet_url)} alt="Contact sheet video mẫu" />
            ) : run.shots[0]?.frame_url ? (
              <img src={resolveApiUrl(run.shots[0].frame_url)} alt="Khung hình tham khảo" />
            ) : (
              <div style={{ padding: 16, textAlign: 'center', color: 'var(--ink-secondary)', fontSize: 12 }}>
                {run.pinned_formula ? `Công thức ghim: ${run.pinned_formula.title}` : 'Đang tách khung hình từ video nguồn...'}
              </div>
            )}
          </div>

          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div className="beat-strip" role="group" aria-label="Nhịp thời gian video mẫu">
              {beats.map((b, i) => (
                <button
                  key={`${b.window_label}-${i}`}
                  type="button"
                  className={`beat-pill tabular-nums${selectedBeatIdx === i ? ' is-active' : ''}`}
                  onClick={() => setSelectedBeatIdx(i)}
                >
                  {b.window_label}
                </button>
              ))}
            </div>
            <div className="beat-detail">
              <strong style={{ marginRight: 5 }}>{activeBeat.role || activeBeat.window_label}:</strong>
              <span>{activeBeat.summary_vi}</span>
            </div>
          </div>
        </div>

        <div className="lessons-panel">
          <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10 }}>
            <div>
              <h2 style={{ margin: 0, fontSize: 16, fontWeight: 600, letterSpacing: '-0.015em' }}>
                Vì sao video gốc hiệu quả?
              </h2>
              <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--ink-secondary)' }}>
                Phân tích chạy song song — không chặn tiến trình tạo khung hình &amp; kịch bản tiếng Việt.
              </p>
            </div>
            <span className="pill pill-green">Tự lưu Kho Xu Hướng</span>
          </div>

          <div className="lessons-grid">
            {[0, 1, 2, 3].map((slot) => {
              const lesson = lessons[slot];
              if (!lesson) {
                return (
                  <div key={slot} className="lesson-card" style={{ opacity: 0.65 }}>
                    <span className="lesson-card-tag tabular-nums">Bài học {slot + 1}</span>
                    <h3 className="lesson-card-title">Đang trích xuất...</h3>
                    <p className="lesson-card-body">Hệ thống đang phân tích nhịp cắt, hook và bố cục giữ chân từ video mẫu.</p>
                  </div>
                );
              }
              return (
                <div key={slot} className="lesson-card">
                  <span className="lesson-card-tag tabular-nums">
                    {slot + 1} · {lesson.category || 'Gợi ý chuyển đổi'}
                  </span>
                  <h3 className="lesson-card-title">{lesson.title}</h3>
                  <p className="lesson-card-body">{lesson.insight_vi || lesson.takeaway_vi}</p>
                </div>
              );
            })}
          </div>

          <div
            style={{
              paddingTop: 10,
              borderTop: '1px solid var(--hairline)',
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'space-between',
              gap: 10,
              fontSize: 12,
              color: 'var(--ink-secondary)',
            }}
          >
            <span>
              {run.formula
                ? `Công thức: ${run.formula.title} · nhịp ${run.formula.pacing_sec_per_cut.toFixed(1)}s/cảnh`
                : 'Kết quả học sẽ tự động dùng làm tham khảo cho các lượt chạy sau.'}
            </span>
            <div className="step2-footer-actions">
              <button
                type="button"
                className="btn-secondary"
                style={{ height: 30, fontSize: 12 }}
                disabled={!run.source_forensics}
                title={
                  run.source_forensics
                    ? hasTranscriptOk
                      ? 'Xem báo cáo mổ xẻ và lời thoại bóc tách từ video mẫu'
                      : 'Xem báo cáo mổ xẻ chi tiết video mẫu'
                    : run.active
                      ? 'Đang đo thông số kỹ thuật...'
                      : 'Chưa có dữ liệu mổ xẻ cho lượt chạy này'
                }
                onClick={() => setShowForensics(true)}
              >
                {run.active && !run.source_forensics
                  ? 'Đang đo thông số...'
                  : hasTranscriptOk
                    ? 'Xem mổ xẻ & lời thoại'
                    : 'Xem mổ xẻ chi tiết'}
              </button>
              <button
                type="button"
                onClick={onOpenLibrary}
                style={{ color: 'var(--tint)', fontWeight: 600, whiteSpace: 'nowrap' }}
              >
                Xem Kho →
              </button>
            </div>
          </div>
        </div>
      </div>

      <ForensicsDetailDialog
        report={showForensics ? (run.source_forensics ?? null) : null}
        title="Mổ xẻ chi tiết video mẫu"
        onClose={() => setShowForensics(false)}
      />
    </section>
  );
}
