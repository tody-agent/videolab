import { resolveApiUrl, withCacheBust } from '../api/client';
import type { RunDetail, ShotSpec } from '../types';
import { AlertIcon, ArrowRightIcon, CheckCircleIcon, EditIcon } from './Icons';

interface Step3StoryboardProps {
  run: RunDetail;
  continuing: boolean;
  onEditShot: (shot: ShotSpec) => void;
  onContinueToStep4: () => void;
  onViewStep4: () => void;
}

function getShotQaBadge(shot: ShotSpec): { label: string; tone: string } {
  const qa = shot.qa1_result;
  if (!qa) {
    return { label: shot.frame_url ? 'Đang kiểm duyệt' : 'Đang tạo frame', tone: 'pill-neutral' };
  }
  const score = Math.round(
    (qa.product_identity + qa.scale_accuracy + (qa.label_text_legibility ?? qa.product_identity)) / 3,
  );
  if (!qa.passed) {
    return { label: 'Cần sửa tay', tone: 'pill-red' };
  }
  if (shot.qa1_retries > 0) {
    return { label: `Đã tự sửa lần ${shot.qa1_retries}/2 · ${score}%`, tone: 'pill-amber' };
  }
  return { label: `Đạt ${score}%`, tone: 'pill-green' };
}

export function Step3Storyboard({
  run,
  continuing,
  onEditShot,
  onContinueToStep4,
  onViewStep4,
}: Step3StoryboardProps) {
  const lock = run.product_lock;
  const shots = run.shots;
  const needsFix = run.status === 'needs_frame_fix' || shots.some((s) => s.qa1_result && !s.qa1_result.passed);
  const canContinue = run.status === 'paused_step3' && !needsFix;
  const canViewStep4 =
    run.step >= 4 ||
    run.status === 'completed' ||
    run.status === 'completed_with_warnings' ||
    run.status === 'policy_blocked' ||
    Boolean(run.output_mp4_url);

  const dims = lock?.estimated_dimensions_cm;
  const dimText = dims && (dims.height || dims.width)
    ? `${dims.height ?? '?'} × ${dims.width ?? '?'} cm`
    : null;
  const handRatio = lock?.scale_anchors?.hand_height_ratio;

  return (
    <section className="step3-wrap" aria-label="Bảng cảnh Storyboard và khóa sản phẩm">
      <div className="product-lock-strip">
        <div className="lock-info">
          <div className="lock-thumbs">
            {(lock?.reference_image_urls ?? []).slice(0, 3).map((url, idx) => (
              <img
                key={url}
                src={resolveApiUrl(url)}
                alt={`Ảnh khóa sản phẩm ${idx + 1}`}
                className="lock-thumb"
              />
            ))}
          </div>
          <div className="lock-meta">
            <div className="lock-title-row">
              <strong>Khóa SP: {lock?.product_name || run.custom_product_note || 'Đang nhận diện...'}</strong>
              {dimText && <span className="pill pill-neutral tabular-nums">{dimText}</span>}
              {typeof handRatio === 'number' && (
                <span className="pill pill-neutral tabular-nums">
                  {Math.round(handRatio * 100)}% bàn tay
                </span>
              )}
              {lock?.exact_label_text?.slice(0, 3).map((txt) => (
                <span key={txt} className="pill pill-tint mono" style={{ fontSize: 11 }}>
                  {txt}
                </span>
              ))}
            </div>
            <div style={{ fontSize: 11.5, color: 'var(--ink-secondary)' }}>
              {lock?.scale_anchors?.prop_comparison
                ? `Mốc tỷ lệ: ${lock.scale_anchors.prop_comparison}`
                : lock?.source_origin === 'custom_upload'
                  ? 'Nguồn khóa: Ảnh sản phẩm tải lên'
                  : 'Nguồn khóa: Trích xuất từ video gốc'}
            </div>
          </div>
        </div>

        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          {canContinue ? (
            <button
              type="button"
              className="btn-primary"
              disabled={continuing}
              onClick={onContinueToStep4}
            >
              <span>{continuing ? 'Đang chuyển...' : 'Tiếp tục tạo video'}</span>
              <ArrowRightIcon size={14} />
            </button>
          ) : canViewStep4 ? (
            <button type="button" className="btn-primary" onClick={onViewStep4}>
              <span>Sang Bước 4: Kiểm duyệt</span>
              <ArrowRightIcon size={14} />
            </button>
          ) : (
            <span className="pill pill-tint">
              <CheckCircleIcon size={12} />
              <span>{run.active ? 'Đang tạo frame & kiểm duyệt...' : 'Chờ xử lý'}</span>
            </span>
          )}
        </div>
      </div>

      {needsFix && (
        <div className="banner banner-red" role="alert">
          <AlertIcon size={16} style={{ flexShrink: 0, marginTop: 1 }} />
          <span>
            <strong>Dừng bảo vệ credit video:</strong> Một hoặc nhiều cảnh chưa đạt QA Chặng 1 sau khi tự sửa tối đa.
            Hãy bấm vào cảnh báo đỏ để chỉnh lời thoại/prompt và bấm <em>Tạo lại cảnh này</em>.
          </span>
        </div>
      )}

      {shots.length === 0 ? (
        <div className="surface-card" style={{ flex: 1, display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--ink-secondary)', fontSize: 13 }}>
          Đang lập kịch bản và tạo frame ảnh Nano Banana 3...
        </div>
      ) : (
        <div className={`storyboard-grid${shots.length <= 4 ? ' is-four' : ''}`}>
          {shots.map((shot) => {
            const badge = getShotQaBadge(shot);
            const failed = Boolean(shot.qa1_result && !shot.qa1_result.passed);
            const humanIndex = shot.shot_index + 1;
            return (
              <button
                key={shot.id ?? shot.shot_index}
                type="button"
                className={`shot-card${failed ? ' is-failed' : ''}`}
                onClick={() => onEditShot(shot)}
                aria-label={`Chỉnh sửa Cảnh ${humanIndex}`}
              >
                <div className="shot-frame">
                  {shot.frame_url ? (
                    <img src={withCacheBust(shot.frame_url, run.updated_at)} alt={`Khung hình Cảnh ${humanIndex}`} />
                  ) : (
                    <span style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>Đang dựng frame...</span>
                  )}
                  <div className="shot-frame-badges">
                    <span className="frame-chip tabular-nums">
                      Cảnh {humanIndex} · {shot.duration_sec.toFixed(1)}s
                    </span>
                    <span className="frame-chip mono">{shot.resolution || '2K'}</span>
                  </div>
                </div>

                <div className="shot-card-body">
                  <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                    <span className={`pill ${badge.tone} tabular-nums`}>{badge.label}</span>
                    {shot.beat_role && (
                      <span style={{ fontSize: 11, color: 'var(--ink-secondary)' }}>{shot.beat_role}</span>
                    )}
                  </div>
                  <p className="shot-script-clamp">{shot.script_vi || 'Chưa có lời thoại'}</p>
                  <div className="shot-card-foot">
                    <span style={{ display: 'inline-flex', alignItems: 'center', gap: 4 }}>
                      <EditIcon size={12} />
                      <span>Chỉnh sửa cảnh</span>
                    </span>
                    <span style={{ color: 'var(--ink-secondary)', fontWeight: 500, fontSize: 11, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', maxWidth: 110 }}>
                      {shot.background_vi}
                    </span>
                  </div>
                </div>
              </button>
            );
          })}
        </div>
      )}
    </section>
  );
}
