import { useEffect, useState } from 'react';
import {
  buildDownloadUrl,
  isNativeDesktop,
  resolveApiUrl,
  saveExportedFileNative,
  withCacheBust,
} from '../api/client';
import type { ExportResponse, RunDetail } from '../types';
import {
  AlertIcon,
  CheckCircleIcon,
  DownloadIcon,
  EditIcon,
  XCircleIcon,
} from './Icons';
import { RemakeCompareDialog } from './RemakeCompareDialog';

interface Step4AuditExportProps {
  run: RunDetail;
  exporting: boolean;
  exportResult: ExportResponse | null;
  onExport: (allowWarning: boolean) => Promise<void>;
  onJumpToShot: (shotIndex: number) => void;
}

interface AuditItem {
  title: string;
  desc: string;
  state: 'pass' | 'warn' | 'fail' | 'pending';
}

export function Step4AuditExport({
  run,
  exporting,
  exportResult,
  onExport,
  onJumpToShot,
}: Step4AuditExportProps) {
  const [warningConfirmed, setWarningConfirmed] = useState(false);
  const [showCompare, setShowCompare] = useState(false);

  useEffect(() => {
    setWarningConfirmed(false);
  }, [run.id, run.status]);

  useEffect(() => {
    setShowCompare(false);
  }, [run.id]);

  const qa2 = run.qa2_result;
  const hardBlocked = run.status === 'policy_blocked' || Boolean(qa2?.hard_blocked);
  const softWarning = !hardBlocked && (run.status === 'completed_with_warnings' || Boolean(qa2?.has_soft_warnings));
  const isCompleted = run.status === 'completed';
  const canExport = !hardBlocked && (isCompleted || (softWarning && warningConfirmed)) && Boolean(run.output_mp4_url || run.output_mp4);

  const labelScores = run.shots
    .map((s) => s.qa1_result?.label_text_legibility)
    .filter((v): v is number => typeof v === 'number');
  const avgLabelScore = labelScores.length
    ? Math.round(labelScores.reduce((a, b) => a + b, 0) / labelScores.length)
    : null;
  const stage2Retries = run.shots.reduce((acc, s) => acc + (s.qa2_retries || 0), 0);

  const auditItems: AuditItem[] = [
    {
      title: 'Nhận diện & tỷ lệ SP',
      desc: qa2
        ? qa2.temporal_product_consistency
          ? 'Giữ nguyên dáng, màu sắc và tỷ lệ sản phẩm xuyên suốt các clip.'
          : 'Có dấu hiệu biến nhẹ hoặc rung chuyển động — nên kiểm tra lại cảnh đánh dấu.'
        : 'Đang chờ kiểm duyệt Chặng 2.',
      state: !qa2 ? 'pending' : qa2.temporal_product_consistency ? 'pass' : 'warn',
    },
    {
      title: 'Chữ nhãn gốc',
      desc: !qa2
        ? 'Đang kiểm tra độ rõ chữ trên nhãn sản phẩm.'
        : avgLabelScore !== null
          ? `Độ rõ chữ nhãn trung bình ${avgLabelScore}% trên các cảnh hiển thị nhãn.`
          : 'Không phát hiện lỗi sai chính tả nhãn sản phẩm.',
      state: !qa2
        ? 'pending'
        : avgLabelScore !== null && avgLabelScore < 85
          ? 'warn'
          : qa2.temporal_product_consistency
            ? 'pass'
            : 'warn',
    },
    {
      title: 'Watermark & sạch rác',
      desc: qa2
        ? qa2.watermark_free
          ? 'Sạch logo TikTok cũ và dấu watermark AI.'
          : 'Phát hiện watermark hoặc logo còn sót — bị chặn xuất.'
        : 'Đang quét watermark từng khung hình.',
      state: !qa2 ? 'pending' : qa2.watermark_free ? 'pass' : 'fail',
    },
    {
      title: 'Chính sách thoại TikTok Shop',
      desc: qa2
        ? qa2.audio_policy_clean
          ? 'Lời thoại và âm thanh gốc an toàn, không chứa từ cam kết tuyệt đối.'
          : 'Phát hiện câu thoại vi phạm chính sách TikTok Shop Việt Nam.'
        : 'Đang nghe và kiểm tra âm thanh gốc tiếng Việt.',
      state: !qa2 ? 'pending' : qa2.audio_policy_clean ? 'pass' : 'fail',
    },
  ];

  const baseVideoUrl = run.output_mp4_url || `/api/runs/${encodeURIComponent(run.id)}/media/output/final.mp4`;
  const inlineVideoUrl = withCacheBust(baseVideoUrl, run.updated_at);
  const effectiveAllowWarning = Boolean(warningConfirmed || exportResult?.warning_confirmed);
  const canDownloadZip = !hardBlocked && (isCompleted || (softWarning && effectiveAllowWarning)) && Boolean(run.bundle_zip_url);
  const resolvedBundleUrl = run.bundle_zip_url ? resolveApiUrl(run.bundle_zip_url) : null;
  const zipHref = canDownloadZip && resolvedBundleUrl
    ? (effectiveAllowWarning ? `${resolvedBundleUrl}${resolvedBundleUrl.includes('?') ? '&' : '?'}allow_warning=true` : resolvedBundleUrl)
    : null;
  const mp4DownloadHref = exportResult?.download_url
    ? buildDownloadUrl(exportResult.download_url, effectiveAllowWarning, true)
    : null;
  const displayedWinScore = run.exported
    ? run.win_score_awarded
    : run.win_score_awarded + (exportResult?.win_score_delta ?? 0);

  const badgeTone = hardBlocked
    ? 'pill-red'
    : softWarning
      ? 'pill-amber'
      : isCompleted
        ? 'pill-green'
        : 'pill-tint';
  const badgeText = hardBlocked
    ? 'Chặn vi phạm'
    : softWarning
      ? 'Cảnh báo mềm'
      : isCompleted
        ? '4/4 Đạt chuẩn'
        : 'Đang dựng & kiểm duyệt';

  return (
    <section className="step4-grid" aria-label="Kiểm duyệt thành phẩm và xuất video">
      <div className="player-panel">
        <div style={{ width: '100%', display: 'flex', alignItems: 'center', justifyContent: 'space-between', fontSize: 12 }}>
          <span style={{ fontWeight: 600 }}>Xem trước thành phẩm</span>
          <span className="mono tabular-nums" style={{ color: 'var(--ink-secondary)' }}>1080×1920 · 9:16</span>
        </div>

        <div className="video-shell">
          {run.output_mp4_url || run.output_mp4 ? (
            <video
              controls
              playsInline
              preload="metadata"
              src={inlineVideoUrl}
              aria-label="Video thành phẩm"
            />
          ) : (
            <div style={{ padding: 20, textAlign: 'center', color: '#a1a1aa', fontSize: 12.5 }}>
              {run.progress_message || 'Đang ghép clip có sẵn âm thanh gốc, phụ đề an toàn và video final.mp4...'}
            </div>
          )}
        </div>

        <div style={{ width: '100%', display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, flexWrap: 'wrap' }}>
          <span className="pill pill-neutral tabular-nums">
            Model: {run.video_model}
          </span>
          <span className="pill pill-tint tabular-nums">
            win_score +{displayedWinScore}
          </span>
          {stage2Retries > 0 && (
            <span className="pill pill-amber tabular-nums">
              Đã tự sửa Chặng 2 ({stage2Retries}x)
            </span>
          )}
        </div>
      </div>

      <div className="audit-panel">
        <div style={{ display: 'flex', alignItems: 'flex-start', justifyContent: 'space-between', gap: 10 }}>
          <div>
            <h2 style={{ margin: 0, fontSize: 17, fontWeight: 600, letterSpacing: '-0.015em' }}>
              Kiểm duyệt TikTok Shop Việt Nam
            </h2>
            <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--ink-secondary)' }}>
              {qa2?.summary_vi || 'Đối chiếu hình ảnh, chữ nhãn, watermark và âm thanh gốc tiếng Việt.'}
            </p>
          </div>
          <span className={`pill ${badgeTone}`}>{badgeText}</span>
        </div>

        <ul className="audit-list" aria-label="4 hạng mục kiểm duyệt">
          {auditItems.map((item) => (
            <li key={item.title} className="audit-row">
              <div style={{ minWidth: 0 }}>
                <div className="audit-row-title">{item.title}</div>
                <div className="audit-row-desc">{item.desc}</div>
              </div>
              <span
                className={`pill ${
                  item.state === 'pass'
                    ? 'pill-green'
                    : item.state === 'warn'
                      ? 'pill-amber'
                      : item.state === 'fail'
                        ? 'pill-red'
                        : 'pill-neutral'
                }`}
              >
                {item.state === 'pass' && <CheckCircleIcon size={12} />}
                {item.state === 'warn' && <AlertIcon size={12} />}
                {item.state === 'fail' && <XCircleIcon size={12} />}
                <span>
                  {item.state === 'pass'
                    ? 'Đạt'
                    : item.state === 'warn'
                      ? 'Cảnh báo'
                      : item.state === 'fail'
                        ? 'Vi phạm'
                        : 'Chờ'}
                </span>
              </span>
            </li>
          ))}
        </ul>

        <div className="forensics-compare-bar">
          <button
            type="button"
            className="btn-secondary"
            style={{ height: 32, fontSize: 12.5, gap: 8 }}
            disabled={!run.forensics_comparison}
            title={
              run.forensics_comparison
                ? 'Xem báo cáo đối chiếu nhịp cắt, máy quay và âm thanh'
                : 'Chưa có dữ liệu đối chiếu với video mẫu'
            }
            onClick={() => setShowCompare(true)}
          >
            <span>Đối chiếu với video mẫu</span>
            {run.forensics_comparison && (
              <span
                className={`pill tabular-nums ${
                  run.forensics_comparison.overall_match_score >= 80
                    ? 'pill-green'
                    : run.forensics_comparison.overall_match_score >= 60
                      ? 'pill-amber'
                      : 'pill-red'
                }`}
              >
                {run.forensics_comparison.overall_match_score}%
              </span>
            )}
          </button>
        </div>

        {qa2 && qa2.flagged_shot_indices.length > 0 && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap', fontSize: 12 }}>
            <span style={{ color: 'var(--ink-secondary)' }}>Sửa nhanh:</span>
            {qa2.flagged_shot_indices.map((idx) => (
              <button
                key={idx}
                type="button"
                className="btn-quiet"
                onClick={() => onJumpToShot(idx)}
              >
                <EditIcon size={12} />
                <span>Sửa Cảnh {idx + 1}</span>
              </button>
            ))}
          </div>
        )}

        {hardBlocked && (
          <div className="banner banner-red" role="alert">
            <XCircleIcon size={16} style={{ flexShrink: 0, marginTop: 1 }} />
            <div>
              <strong>Bị chặn xuất do vi phạm chính sách cứng.</strong>{' '}
              {(qa2?.issues_vi ?? []).join(' · ') || 'Hãy sửa cảnh bị đánh dấu rồi chạy lại kiểm duyệt.'}
            </div>
          </div>
        )}

        {softWarning && (
          <div className="banner banner-amber" style={{ flexDirection: 'column', gap: 6 }} role="alert">
            <div style={{ display: 'flex', alignItems: 'flex-start', gap: 7 }}>
              <AlertIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
              <span>
                <strong>Cảnh báo mềm:</strong> {(qa2?.issues_vi ?? []).join(' · ') || qa2?.summary_vi}
              </span>
            </div>
            <label className="checkbox-row" style={{ fontSize: 12, fontWeight: 500 }}>
              <input
                type="checkbox"
                checked={warningConfirmed}
                onChange={(e) => setWarningConfirmed(e.target.checked)}
              />
              <span>Tôi hiểu cảnh báo và vẫn muốn xuất (+0 win_score)</span>
            </label>
          </div>
        )}

        {exportResult && !hardBlocked && (
          <div className="banner banner-green" role="status">
            <CheckCircleIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
            <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
              <span>
                Sẵn sàng tải <strong>{exportResult.filename}</strong>
                {exportResult.win_score_delta > 0 ? ` (+${exportResult.win_score_delta} win_score)` : ' (+0 win_score)'}.
              </span>
              {mp4DownloadHref && (
                <a
                  href={mp4DownloadHref}
                  download={exportResult.filename}
                  style={{ color: 'inherit', fontWeight: 700, textDecoration: 'underline' }}
                  onClick={(ev) => {
                    if (isNativeDesktop()) {
                      ev.preventDefault();
                      void saveExportedFileNative(run.id, 'mp4', exportResult.filename, effectiveAllowWarning);
                    }
                  }}
                >
                  Tải lại MP4
                </a>
              )}
            </div>
          </div>
        )}

        <div className="export-actions">
          <button
            type="button"
            className="btn-primary"
            style={{ width: '100%', height: 40 }}
            disabled={!canExport || exporting}
            onClick={() => onExport(softWarning && warningConfirmed)}
          >
            <DownloadIcon size={15} />
            <span>{exporting ? 'Đang chuẩn bị xuất...' : 'Xuất video hoàn chỉnh (.mp4)'}</span>
          </button>

          <div className="export-row-secondary">
            {zipHref ? (
              <a
                href={zipHref}
                download={`videolab-${run.id}-clips.zip`}
                className="btn-secondary"
                style={{ flex: 1 }}
                onClick={(ev) => {
                  if (isNativeDesktop()) {
                    ev.preventDefault();
                    void saveExportedFileNative(
                      run.id,
                      'zip',
                      `videolab-${run.id}-clips.zip`,
                      effectiveAllowWarning,
                    );
                  }
                }}
              >
                <DownloadIcon size={14} />
                <span>Tải gói clip (.zip)</span>
              </a>
            ) : null}
          </div>
        </div>
      </div>

      <RemakeCompareDialog
        comparison={showCompare ? (run.forensics_comparison ?? null) : null}
        onClose={() => setShowCompare(false)}
        onJumpToShot={onJumpToShot}
      />
    </section>
  );
}
