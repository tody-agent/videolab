import { useEffect, useId, useRef } from 'react';
import type {
  AnomalyCode,
  ComparedAgainst,
  RemakeComparisonReport,
  ShotMatchStatus,
} from '../types';
import { ASR_STATUS_FALLBACK_VI, CAMERA_LABELS } from './ForensicsDetailDialog';
import { AlertIcon, CheckCircleIcon, EditIcon, InfoIcon, XCircleIcon, XIcon } from './Icons';

const COMPARED_AGAINST_LABELS: Record<ComparedAgainst, string> = {
  source_video: 'Video mẫu',
  pinned_formula: 'Công thức đã ghim',
  planned_shots: 'Kịch bản dự kiến',
};

const SHOT_STATUS_LABELS: Record<ShotMatchStatus, string> = {
  match: 'Khớp',
  warn: 'Lưu ý',
  drift: 'Lệch',
};

const ANOMALY_CODE_LABELS: Record<AnomalyCode, string> = {
  frozen_clip: 'Clip đứng hình',
  silent_speech_clip: 'Cảnh có thoại bị câm',
  pacing_drift: 'Lệch nhịp cắt',
  camera_mismatch: 'Khác chuyển động máy',
  no_audio: 'Thiếu âm thanh',
  speech_language_mismatch: 'Lệch ngôn ngữ thoại',
  script_drift: 'Lệch lời thoại dự kiến',
};

interface RemakeCompareDialogProps {
  comparison: RemakeComparisonReport | null;
  onClose: () => void;
  onJumpToShot: (shotIndex: number) => void;
}

function scoreTone(score: number): 'green' | 'amber' | 'red' {
  if (score >= 80) return 'green';
  if (score >= 60) return 'amber';
  return 'red';
}

function scoreLabel(score: number): string {
  if (score >= 80) return 'Khớp cao';
  if (score >= 60) return 'Tương đối khớp';
  return 'Cần xem lại';
}

function formatSec(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return '—';
  return `${value.toFixed(1)}s`;
}

function formatPct(ratio: number | null): string {
  if (ratio === null || !Number.isFinite(ratio)) return '—';
  return `${Math.round(ratio * 100)}%`;
}

export function RemakeCompareDialog({
  comparison,
  onClose,
  onJumpToShot,
}: RemakeCompareDialogProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const onCloseRef = useRef(onClose);
  const titleId = useId();
  const tableCaptionId = useId();

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (comparison) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [comparison]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    const handleClose = () => {
      dialog.returnValue = '';
      onCloseRef.current();
    };
    dialog.addEventListener('close', handleClose);

    // Light-dismiss fallback when browser lacks HTMLDialogElement.prototype.closedBy
    let cleanupFallback: (() => void) | undefined;
    if (typeof HTMLDialogElement !== 'undefined' && !('closedBy' in HTMLDialogElement.prototype)) {
      let pressedOutside = false;
      const isOutside = (ev: PointerEvent) => {
        const r = dialog.getBoundingClientRect();
        return (
          ev.clientX < r.left ||
          ev.clientX > r.right ||
          ev.clientY < r.top ||
          ev.clientY > r.bottom
        );
      };
      const onPointerDown = (ev: PointerEvent) => {
        pressedOutside = isOutside(ev);
      };
      const onPointerUp = (ev: PointerEvent) => {
        if (pressedOutside && isOutside(ev) && dialog.open) {
          dialog.close();
        }
        pressedOutside = false;
      };
      dialog.addEventListener('pointerdown', onPointerDown);
      dialog.addEventListener('pointerup', onPointerUp);
      cleanupFallback = () => {
        dialog.removeEventListener('pointerdown', onPointerDown);
        dialog.removeEventListener('pointerup', onPointerUp);
      };
    }

    return () => {
      dialog.removeEventListener('close', handleClose);
      cleanupFallback?.();
    };
  }, []);

  const handleJump = (shotIndex: number) => {
    dialogRef.current?.close();
    onJumpToShot(shotIndex);
  };

  const overallTone = comparison ? scoreTone(comparison.overall_match_score) : 'green';
  const pillars = comparison
    ? [
        {
          label: 'Nhịp cắt',
          score: comparison.pacing_score,
          detail: `Mẫu ${formatSec(comparison.source_avg_shot_sec)}/cảnh · Tạo ${formatSec(comparison.output_avg_shot_sec)}/cảnh`,
        },
        {
          label: 'Chuyển động máy',
          score: comparison.camera_motion_score,
          detail: `${comparison.shot_rows.filter((r) => r.status === 'match').length}/${comparison.shot_rows.length} cảnh khớp tổng thể`,
        },
        {
          label: 'Âm thanh',
          score: comparison.audio_score,
          detail: [
            comparison.source_bpm != null || comparison.output_bpm != null
              ? `BPM ${comparison.source_bpm != null ? Math.round(comparison.source_bpm) : '—'} → ${comparison.output_bpm != null ? Math.round(comparison.output_bpm) : '—'}`
              : null,
            comparison.source_speech_ratio != null || comparison.output_speech_ratio != null
              ? `Thoại ${formatPct(comparison.source_speech_ratio)} → ${formatPct(comparison.output_speech_ratio)}`
              : null,
          ]
            .filter(Boolean)
            .join(' · ') || 'Không có dữ liệu âm thanh đối chiếu',
        },
      ]
    : [];

  return (
    <dialog
      ref={dialogRef}
      className="shot-dialog forensics-dialog"
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
    >
      {comparison && (
        <div className="forensics-dialog-inner">
          <div className="dialog-head">
            <div style={{ minWidth: 0 }}>
              <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
                <h1 id={titleId}>Đối chiếu với video mẫu</h1>
                <span className={`pill pill-${overallTone} tabular-nums`}>
                  {overallTone === 'green' ? (
                    <CheckCircleIcon size={12} />
                  ) : overallTone === 'amber' ? (
                    <AlertIcon size={12} />
                  ) : (
                    <XCircleIcon size={12} />
                  )}
                  <span>
                    {comparison.overall_match_score}% · {scoreLabel(comparison.overall_match_score)}
                  </span>
                </span>
              </div>
              <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                Đối chiếu với: {COMPARED_AGAINST_LABELS[comparison.compared_against] ?? comparison.compared_against}
              </div>
            </div>
            <button
              type="button"
              className="icon-btn"
              onClick={() => dialogRef.current?.close()}
              aria-label="Đóng bảng đối chiếu"
            >
              <XIcon size={15} />
            </button>
          </div>

          <div className="dialog-body forensics-dialog-body">
            <div className="pillar-bars" aria-label="Điểm đối chiếu theo 3 trụ cột">
              {pillars.map((pillar) => {
                const tone = pillar.score !== null ? scoreTone(pillar.score) : 'neutral';
                return (
                  <div key={pillar.label} className="pillar-row">
                    <div className="pillar-head">
                      <span className="pillar-label">{pillar.label}</span>
                      <span className="pillar-score tabular-nums">
                        {pillar.score !== null ? `${pillar.score}%` : 'Không áp dụng'}
                      </span>
                    </div>
                    <div className="pillar-track" aria-hidden="true">
                      <div
                        className={`pillar-fill is-${tone}`}
                        style={{ width: `${pillar.score ?? 0}%` }}
                      />
                    </div>
                    <div className="pillar-detail tabular-nums">{pillar.detail}</div>
                  </div>
                );
              })}
            </div>

            {comparison.output_transcript && (
              <div className="forensics-transcript-box" aria-label="Lời thoại thực tế trong thành phẩm (tinyasr)">
                <div className="forensics-transcript-head">
                  <div className="forensics-transcript-meta">
                    <strong style={{ fontSize: 12.5 }}>Lời thoại thực tế trong thành phẩm (tinyasr)</strong>
                    {comparison.output_transcript.detected_language && (
                      <span className="pill pill-tint tabular-nums">
                        {comparison.output_transcript.detected_language.toUpperCase()}
                        {comparison.output_transcript.language_confidence !== null
                          ? ` · ${formatPct(comparison.output_transcript.language_confidence)}`
                          : ''}
                      </span>
                    )}
                    {comparison.output_transcript.script_coverage_ratio !== null && (
                      <span
                        className={`pill tabular-nums ${
                          comparison.output_transcript.script_coverage_ratio >= 0.7
                            ? 'pill-green'
                            : comparison.output_transcript.script_coverage_ratio >= 0.4
                              ? 'pill-amber'
                              : 'pill-red'
                        }`}
                      >
                        Khớp kịch bản {formatPct(comparison.output_transcript.script_coverage_ratio)}
                      </span>
                    )}
                  </div>
                </div>

                {comparison.output_transcript.policy_warnings_vi.length > 0 && (
                  <div className="banner banner-amber" role="alert">
                    <AlertIcon size={14} style={{ flexShrink: 0, marginTop: 1 }} />
                    <div>{comparison.output_transcript.policy_warnings_vi.join(' · ')}</div>
                  </div>
                )}

                {comparison.output_transcript.status === 'ok' ? (
                  <div className="forensics-transcript-list scroll-region">
                    {comparison.output_transcript.full_text.trim()
                      ? comparison.output_transcript.full_text
                      : '—'}
                  </div>
                ) : (
                  <p className="forensics-transcript-muted">
                    {comparison.output_transcript.note_vi ||
                      ASR_STATUS_FALLBACK_VI[comparison.output_transcript.status]}
                  </p>
                )}
              </div>
            )}

            {comparison.anomalies.length > 0 && (
              <div className="anomaly-section">
                <h2 className="forensics-section-title">Cảnh báo kỹ thuật ({comparison.anomalies.length})</h2>
                <ul className="anomaly-list">
                  {comparison.anomalies.map((anomaly, idx) => (
                    <li key={`${anomaly.code}-${anomaly.shot_index ?? 'global'}-${idx}`} className="anomaly-item">
                      <div style={{ minWidth: 0, flex: 1, display: 'flex', flexDirection: 'column', gap: 3 }}>
                        <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
                          <span className={`pill ${anomaly.severity === 'warn' ? 'pill-amber' : 'pill-tint'}`}>
                            {anomaly.severity === 'warn' ? <AlertIcon size={12} /> : <InfoIcon size={12} />}
                            <span>{ANOMALY_CODE_LABELS[anomaly.code] ?? anomaly.code}</span>
                          </span>
                          {anomaly.shot_index !== null && (
                            <span className="tabular-nums" style={{ fontSize: 11.5, color: 'var(--ink-secondary)' }}>
                              Cảnh {anomaly.shot_index + 1}
                            </span>
                          )}
                        </div>
                        <div style={{ fontSize: 12, color: 'var(--ink)' }}>{anomaly.message_vi}</div>
                      </div>
                      {anomaly.shot_index !== null && (
                        <button
                          type="button"
                          className="btn-quiet"
                          onClick={() => handleJump(anomaly.shot_index!)}
                        >
                          <EditIcon size={12} />
                          <span>Sửa Cảnh {anomaly.shot_index + 1}</span>
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              </div>
            )}

            <div
              tabIndex={0}
              role="region"
              aria-labelledby={tableCaptionId}
              className="forensics-table-wrap"
            >
              <table className="forensics-table forensics-compare-table">
                <caption id={tableCaptionId} className="sr-only">
                  Bảng đối chiếu từng cảnh giữa video mẫu và thành phẩm
                </caption>
                <thead>
                  <tr>
                    <th scope="col">Cảnh</th>
                    <th scope="col">Máy mẫu → tạo</th>
                    <th scope="col">TL mẫu → tạo</th>
                    <th scope="col">Lặp khung</th>
                    <th scope="col">Âm lượng</th>
                    <th scope="col">Trạng thái</th>
                    <th scope="col">Ghi chú</th>
                  </tr>
                </thead>
                <tbody className="tabular-nums">
                  {comparison.shot_rows.map((row) => (
                    <tr key={row.shot_index}>
                      <th scope="row">Cảnh {row.shot_index + 1}</th>
                      <td>
                        {row.source_camera ? (CAMERA_LABELS[row.source_camera] ?? row.source_camera) : '—'}
                        {' → '}
                        {CAMERA_LABELS[row.output_camera] ?? row.output_camera}
                      </td>
                      <td>
                        {formatSec(row.source_duration_sec)} → {formatSec(row.output_duration_sec)}
                      </td>
                      <td>{formatPct(row.dup_frame_ratio)}</td>
                      <td>{row.rms_dbfs !== null ? `${row.rms_dbfs.toFixed(1)} dB` : '—'}</td>
                      <td>
                        <span
                          className={`pill ${
                            row.status === 'match'
                              ? 'pill-green'
                              : row.status === 'warn'
                                ? 'pill-amber'
                                : 'pill-red'
                          }`}
                        >
                          {row.status === 'match' && <CheckCircleIcon size={12} />}
                          {row.status === 'warn' && <AlertIcon size={12} />}
                          {row.status === 'drift' && <XCircleIcon size={12} />}
                          <span>{SHOT_STATUS_LABELS[row.status] ?? row.status}</span>
                        </span>
                      </td>
                      <td>
                        <div>{row.note_vi || '—'}</div>
                        {(row.spoken_match_ratio != null || row.spoken_text?.trim()) && (
                          <div
                            className="forensics-shot-spoken"
                            title={row.spoken_text || undefined}
                          >
                            {row.spoken_match_ratio != null
                              ? `Khớp thoại ${formatPct(row.spoken_match_ratio)}`
                              : ''}
                            {row.spoken_match_ratio != null && row.spoken_text?.trim() ? ' · ' : ''}
                            {row.spoken_text?.trim() || ''}
                          </div>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>

          <div className="dialog-foot">
            <button
              type="button"
              className="btn-secondary"
              autoFocus
              onClick={() => dialogRef.current?.close()}
            >
              Đóng
            </button>
          </div>
        </div>
      )}
    </dialog>
  );
}
