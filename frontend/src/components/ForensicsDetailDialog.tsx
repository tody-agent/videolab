import { useEffect, useId, useRef, useState } from 'react';
import type {
  AsrStatus,
  CameraMotionKind,
  MotionRegime,
  ProductionKind,
  SfxKind,
  TransitionKind,
  VideoForensicsReport,
} from '../types';
import { AlertIcon, CheckCircleIcon, XIcon } from './Icons';

export const ASR_STATUS_FALLBACK_VI: Record<Exclude<AsrStatus, 'ok'>, string> = {
  model_not_installed: 'Chưa tải gói phân tích lời thoại cục bộ (tinyasr). Vào mục Kết nối & Tín dụng để tải mô hình.',
  no_speech: 'Không phát hiện lời thoại rõ ràng trong video.',
  unsupported_language: 'Ngôn ngữ thoại chưa được gói mô hình cục bộ hỗ trợ.',
  disabled: 'Phân tích lời thoại cục bộ (tinyasr) đang tắt trong cài đặt.',
  error: 'Không thể bóc tách lời thoại từ âm thanh video.',
};

export const TRANSITION_LABELS: Record<TransitionKind, string> = {
  start: 'Mở đầu',
  hard_cut: 'Cắt cứng',
  jump_cut: 'Cắt giật',
  fade_black: 'Mờ đen',
  fade_white: 'Mờ trắng',
  flash: 'Chớp sáng',
  dissolve: 'Hòa tan',
  wipe_slide: 'Quét/trượt',
};

export const CAMERA_LABELS: Record<CameraMotionKind, string> = {
  static: 'Tĩnh',
  push_in: 'Đẩy vào',
  pull_out: 'Kéo ra',
  pan_left: 'Lia trái',
  pan_right: 'Lia phải',
  tilt_up: 'Ngước lên',
  tilt_down: 'Cúi xuống',
  handheld: 'Cầm tay',
  ken_burns_still: 'Zoom ảnh tĩnh',
  unknown: 'Chưa rõ',
};

export const MOTION_REGIME_LABELS: Record<MotionRegime, string> = {
  static_hold: 'Đứng tĩnh',
  anchored_pose: 'Giữ dáng',
  articulated_action: 'Thao tác rõ',
};

export const PRODUCTION_LABELS: Record<ProductionKind, string> = {
  live_action: 'Quay thật',
  ai_generated: 'Video AI',
  code_graphic: 'Đồ họa / Motion',
  still_motion: 'Ảnh tĩnh chuyển động',
  mixed: 'Kết hợp',
};

export const SFX_LABELS: Record<SfxKind, string> = {
  whoosh: 'Vút',
  impact: 'Va chạm',
  pop: 'Bật nhẹ',
  ding: 'Chuông',
  click: 'Tách',
  hit: 'Nhấn nhịp',
};

interface ForensicsDetailDialogProps {
  report: VideoForensicsReport | null;
  title: string;
  onClose: () => void;
}

function formatSec(value: number): string {
  return `${value.toFixed(1)}s`;
}

function formatPct(ratio: number): string {
  return `${Math.round(ratio * 100)}%`;
}

function formatDbfs(value: number | null): string {
  if (value === null || !Number.isFinite(value)) return '—';
  return `${value.toFixed(1)} dBFS`;
}

function formatCameraSummary(camera: VideoForensicsReport['shots'][number]['camera']): string {
  const label = CAMERA_LABELS[camera.kind] ?? camera.kind;
  const parts: string[] = [];
  if (Math.abs(camera.net_zoom_pct) >= 1) {
    const sign = camera.net_zoom_pct > 0 ? '+' : '';
    parts.push(`zoom ${sign}${camera.net_zoom_pct.toFixed(1)}%`);
  }
  if (Math.abs(camera.pan_x_pct) >= 2) {
    parts.push(`X ${camera.pan_x_pct > 0 ? '+' : ''}${camera.pan_x_pct.toFixed(0)}%`);
  }
  if (Math.abs(camera.pan_y_pct) >= 2) {
    parts.push(`Y ${camera.pan_y_pct > 0 ? '+' : ''}${camera.pan_y_pct.toFixed(0)}%`);
  }
  return parts.length > 0 ? `${label} (${parts.join(', ')})` : label;
}

export function ForensicsDetailDialog({ report, title, onClose }: ForensicsDetailDialogProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const onCloseRef = useRef(onClose);
  const copyTimerRef = useRef<number | null>(null);
  const copySeqRef = useRef(0);
  const lastCopyMsgRef = useRef('');
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle');
  const [copyMessage, setCopyMessage] = useState('');
  const titleId = useId();
  const tableCaptionId = useId();

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  useEffect(() => {
    copySeqRef.current += 1;
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    setCopyState('idle');
    setCopyMessage('');
  }, [report]);

  useEffect(() => {
    return () => {
      copySeqRef.current += 1;
      if (copyTimerRef.current !== null) {
        window.clearTimeout(copyTimerRef.current);
        copyTimerRef.current = null;
      }
    };
  }, []);

  const handleCopyTranscript = async (text: string) => {
    if (!text.trim()) return;
    const seq = ++copySeqRef.current;
    if (copyTimerRef.current !== null) {
      window.clearTimeout(copyTimerRef.current);
      copyTimerRef.current = null;
    }
    let ok = false;
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      try {
        await navigator.clipboard.writeText(text);
        ok = true;
      } catch {
        ok = false;
      }
    }
    if (copySeqRef.current !== seq) return;
    const baseMsg = ok ? 'Đã sao chép' : 'Không thể sao chép';
    const nextMsg = baseMsg === lastCopyMsgRef.current ? `${baseMsg}\u00A0` : baseMsg;
    lastCopyMsgRef.current = nextMsg;
    setCopyState(ok ? 'copied' : 'failed');
    setCopyMessage(nextMsg);
    copyTimerRef.current = window.setTimeout(() => {
      if (copySeqRef.current !== seq) return;
      setCopyState('idle');
      setCopyMessage('');
      copyTimerRef.current = null;
    }, 2200);
  };

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (report) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [report]);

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

  const audio = report?.audio ?? null;
  const transcript = audio?.transcript ?? null;
  const transitionEntries = report ? Object.entries(report.transition_counts).filter(([, count]) => count > 0) : [];

  return (
    <dialog
      ref={dialogRef}
      className="shot-dialog forensics-dialog"
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
    >
      {report && (
        <div className="forensics-dialog-inner">
          <div className="dialog-head">
            <div style={{ minWidth: 0 }}>
              <h1 id={titleId}>{title}</h1>
              <div className="tabular-nums" style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                {formatSec(report.duration_sec)} · {report.width}×{report.height} · {Math.round(report.fps)} fps · Phân tích {report.analysis_ms} ms
              </div>
            </div>
            <button
              type="button"
              className="icon-btn"
              onClick={() => dialogRef.current?.close()}
              aria-label="Đóng chi tiết mổ xẻ"
            >
              <XIcon size={15} />
            </button>
          </div>

          <div className="dialog-body forensics-dialog-body">
            {(report.truncated || report.warnings.length > 0) && (
              <div className="banner banner-amber">
                <AlertIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
                <div>
                  {report.truncated && (
                    <div><strong>Lưu ý:</strong> Video dài nên báo cáo chỉ đo phần đầu để đảm bảo tốc độ.</div>
                  )}
                  {report.warnings.map((w, i) => (
                    <div key={i}>{w}</div>
                  ))}
                </div>
              </div>
            )}

            <div className="forensics-kpi-grid tabular-nums">
              <div className="forensics-kpi-card">
                <span className="forensics-kpi-label">Số cảnh</span>
                <strong className="forensics-kpi-value">{report.shots.length} cảnh</strong>
                <span className="forensics-kpi-sub">{report.candidate_frames.length} khung chọn lọc</span>
              </div>
              <div className="forensics-kpi-card">
                <span className="forensics-kpi-label">Nhịp cắt TB</span>
                <strong className="forensics-kpi-value">{report.avg_shot_sec.toFixed(1)}s/cảnh</strong>
                <span className="forensics-kpi-sub">
                  {transitionEntries.length > 0
                    ? transitionEntries
                        .map(([k, v]) => `${TRANSITION_LABELS[k as TransitionKind] ?? k}: ${v}`)
                        .join(' · ')
                    : 'Chưa có chuyển cảnh'}
                </span>
              </div>
              <div className="forensics-kpi-card">
                <span className="forensics-kpi-label">Nhịp nhạc &amp; cắt</span>
                <strong className="forensics-kpi-value">
                  {audio?.bpm != null ? `${Math.round(audio.bpm)} BPM` : '—'}
                </strong>
                <span className="forensics-kpi-sub">
                  {audio?.beat_sync_ratio != null
                    ? `Khớp nhịp ${formatPct(audio.beat_sync_ratio)}`
                    : audio?.music_present
                      ? 'Có nhạc nền'
                      : 'Không phát hiện nhịp rõ'}
                </span>
              </div>
              <div className="forensics-kpi-card">
                <span className="forensics-kpi-label">Ước đoán sản xuất</span>
                <strong className="forensics-kpi-value">
                  {PRODUCTION_LABELS[report.production_guess.kind] ?? report.production_guess.kind}
                </strong>
                <span className="forensics-kpi-sub">
                  Tin cậy {formatPct(report.production_guess.confidence)}
                </span>
              </div>
            </div>

            {report.production_guess.evidence_vi.length > 0 && (
              <div className="forensics-note-strip">
                {report.production_guess.evidence_vi.map((item, idx) => (
                  <span key={idx}>{item}</span>
                ))}
              </div>
            )}

            <div className="forensics-audio-strip tabular-nums" aria-label="Thông số âm thanh">
              {report.has_audio && audio ? (
                <>
                  <div className="forensics-audio-metrics">
                    <span className="pill pill-neutral">Âm lượng TB: {formatDbfs(audio.rms_dbfs)}</span>
                    <span className="pill pill-neutral">Đỉnh: {formatDbfs(audio.peak_dbfs)}</span>
                    <span className="pill pill-tint">Thoại: {formatPct(audio.speech_ratio)}</span>
                    <span className="pill pill-neutral">Im lặng: {formatPct(audio.silent_ratio)}</span>
                    <span className={`pill ${audio.music_present ? 'pill-green' : 'pill-neutral'}`}>
                      {audio.music_present ? 'Có nhạc nền' : 'Không rõ nhạc nền'}
                    </span>
                    <span className="pill pill-neutral">
                      {audio.voice_segments.length} đoạn thoại · {audio.sfx_hits.length} SFX
                    </span>
                  </div>
                  {audio.sfx_hits.length > 0 && (
                    <div className="forensics-sfx-row">
                      {audio.sfx_hits.slice(0, 8).map((hit, idx) => (
                        <span key={`${hit.t_sec}-${idx}`} className="forensics-sfx-chip">
                          {SFX_LABELS[hit.kind] ?? hit.kind} {formatSec(hit.t_sec)}
                          {hit.near_cut ? ' · sát cắt' : ''}
                        </span>
                      ))}
                    </div>
                  )}
                </>
              ) : (
                <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                  Video không có kênh âm thanh.
                </div>
              )}
            </div>

            {transcript && (
              <div className="forensics-transcript-box" aria-label="Lời thoại bóc tách (tinyasr)">
                <div className="forensics-transcript-head">
                  <div className="forensics-transcript-meta">
                    <strong style={{ fontSize: 12.5 }}>Lời thoại bóc tách (tinyasr)</strong>
                    {transcript.detected_language && (
                      <span className="pill pill-tint tabular-nums">
                        {transcript.detected_language.toUpperCase()}
                        {transcript.language_confidence !== null
                          ? ` · ${formatPct(transcript.language_confidence)}`
                          : ''}
                      </span>
                    )}
                    {transcript.status === 'ok' && transcript.words_per_sec !== null && (
                      <span className="pill pill-neutral tabular-nums">
                        {transcript.words_per_sec.toFixed(1)} từ/s
                      </span>
                    )}
                  </div>
                  {transcript.status === 'ok' && transcript.full_text.trim() && (
                    <span className="forensics-copy-wrap">
                      <button
                        type="button"
                        className="btn-quiet forensics-copy-btn"
                        onClick={() => void handleCopyTranscript(transcript.full_text)}
                      >
                        {copyState === 'copied' && <CheckCircleIcon size={12} />}
                        <span>Sao chép</span>
                      </button>
                      <span
                        className="forensics-copy-status"
                        role="status"
                        data-state={copyState}
                      >
                        {copyMessage}
                      </span>
                    </span>
                  )}
                </div>

                {transcript.status === 'ok' ? (
                  <div className="forensics-transcript-list scroll-region">
                    {transcript.segments.length > 0 ? (
                      transcript.segments.map((seg, idx) => (
                        <div key={`${seg.start_sec}-${idx}`} className="forensics-transcript-row">
                          <span className="mono tabular-nums forensics-transcript-time">
                            [{seg.start_sec.toFixed(1)}–{seg.end_sec.toFixed(1)}s]
                          </span>
                          <span>{seg.text}</span>
                        </div>
                      ))
                    ) : (
                      <div>{transcript.full_text || '—'}</div>
                    )}
                  </div>
                ) : (
                  <p className="forensics-transcript-muted">
                    {transcript.note_vi || ASR_STATUS_FALLBACK_VI[transcript.status]}
                  </p>
                )}
              </div>
            )}

            <div
              tabIndex={0}
              role="region"
              aria-labelledby={tableCaptionId}
              className="forensics-table-wrap"
            >
              <table className="forensics-table forensics-detail-table">
                <caption id={tableCaptionId} className="sr-only">
                  Danh sách chi tiết từng cảnh phân tích được
                </caption>
                <thead>
                  <tr>
                    <th scope="col">Cảnh</th>
                    <th scope="col">Khoảng</th>
                    <th scope="col">TL</th>
                    <th scope="col">Chuyển cảnh</th>
                    <th scope="col">Máy quay</th>
                    <th scope="col">Chuyển động</th>
                    <th scope="col">Lặp khung</th>
                    <th scope="col">Âm thanh</th>
                    <th scope="col">Độ nét / Vùng an toàn</th>
                  </tr>
                </thead>
                <tbody className="tabular-nums">
                  {report.shots.map((shot) => (
                    <tr key={shot.shot_index}>
                      <th scope="row">Cảnh {shot.shot_index + 1}</th>
                      <td>{formatSec(shot.start_sec)}–{formatSec(shot.end_sec)}</td>
                      <td>{formatSec(shot.duration_sec)}</td>
                      <td>{TRANSITION_LABELS[shot.transition_in] ?? shot.transition_in}</td>
                      <td>{formatCameraSummary(shot.camera)}</td>
                      <td>{MOTION_REGIME_LABELS[shot.motion_regime] ?? shot.motion_regime}</td>
                      <td>{formatPct(shot.dup_frame_ratio)}</td>
                      <td>
                        <div>
                          {shot.has_speech ? 'Có thoại' : 'Không thoại'}
                          {shot.rms_dbfs !== null ? ` · ${shot.rms_dbfs.toFixed(1)} dB` : ''}
                        </div>
                        {shot.spoken_text?.trim() && (
                          <div className="forensics-shot-spoken" title={shot.spoken_text}>
                            {shot.spoken_text}
                          </div>
                        )}
                      </td>
                      <td>
                        {Math.round(shot.spatial.sharpness)} · {formatPct(shot.spatial.safe_zone_clean_score)}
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
