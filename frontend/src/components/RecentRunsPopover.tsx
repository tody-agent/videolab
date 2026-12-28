import { useEffect, useRef, useState } from 'react';
import type { RunSummary } from '../types';
import { ClockIcon, PlayIcon } from './Icons';

interface RecentRunsPopoverProps {
  runs: RunSummary[];
  onRefresh: () => void;
  onOpenRun: (run: RunSummary) => void;
  onResumeRun: (runId: string) => void;
}

const POPOVER_ID = 'recent-runs-popover';

function getRunStatusMeta(run: RunSummary): { label: string; tone: string } {
  if (run.active) return { label: 'Đang chạy', tone: 'pill-tint' };
  if (run.status === 'paused_step3') return { label: 'Chờ duyệt B3', tone: 'pill-tint' };
  if (run.status === 'needs_frame_fix') return { label: 'Cần sửa cảnh', tone: 'pill-red' };
  if (run.interrupted) return { label: 'Gián đoạn', tone: 'pill-amber' };
  switch (run.status) {
    case 'completed':
      return { label: 'Hoàn tất', tone: 'pill-green' };
    case 'completed_with_warnings':
      return { label: 'Cảnh báo', tone: 'pill-amber' };
    case 'policy_blocked':
      return { label: 'Chặn vi phạm', tone: 'pill-red' };
    case 'failed':
      return { label: 'Lỗi', tone: 'pill-red' };
    case 'cancelled':
      return { label: 'Đã hủy', tone: 'pill-neutral' };
    default:
      return { label: 'Đang chờ', tone: 'pill-neutral' };
  }
}

function formatRunTitle(run: RunSummary): string {
  if (run.product_name && run.product_name.trim()) return run.product_name.trim();
  if (run.source_url) {
    try {
      const u = new URL(run.source_url);
      return u.pathname.split('/').filter(Boolean).slice(-1)[0] || run.id;
    } catch {
      return run.id;
    }
  }
  return run.id;
}

function formatRelativeTime(iso: string): string {
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return '';
  const diffMin = Math.floor((Date.now() - ts) / 60000);
  if (diffMin < 1) return 'Vừa xong';
  if (diffMin < 60) return `${diffMin}p trước`;
  const diffHr = Math.floor(diffMin / 60);
  if (diffHr < 24) return `${diffHr}g trước`;
  return `${Math.floor(diffHr / 24)}n trước`;
}

export function RecentRunsPopover({
  runs,
  onRefresh,
  onOpenRun,
  onResumeRun,
}: RecentRunsPopoverProps) {
  const supportsNativePopover =
    typeof HTMLElement !== 'undefined' && Object.hasOwn(HTMLElement.prototype, 'popover');

  const popoverRef = useRef<HTMLDivElement | null>(null);
  const anchorRef = useRef<HTMLDivElement | null>(null);
  const [fallbackOpen, setFallbackOpen] = useState(false);

  useEffect(() => {
    if (!supportsNativePopover && fallbackOpen) {
      const onDocClick = (ev: MouseEvent) => {
        if (anchorRef.current && !anchorRef.current.contains(ev.target as Node)) {
          setFallbackOpen(false);
        }
      };
      const onKey = (ev: KeyboardEvent) => {
        if (ev.key === 'Escape') setFallbackOpen(false);
      };
      document.addEventListener('mousedown', onDocClick);
      document.addEventListener('keydown', onKey);
      return () => {
        document.removeEventListener('mousedown', onDocClick);
        document.removeEventListener('keydown', onKey);
      };
    }
  }, [supportsNativePopover, fallbackOpen]);

  const hidePopover = () => {
    if (supportsNativePopover) {
      const el = popoverRef.current as (HTMLDivElement & { hidePopover?: () => void }) | null;
      el?.hidePopover?.();
    } else {
      setFallbackOpen(false);
    }
  };

  const renderPanelContent = () => (
    <>
      <div className="popover-head">
        <span>10 lượt chạy gần đây</span>
        <span className="pill pill-neutral tabular-nums">{runs.length}</span>
      </div>
      <div className="popover-list">
        {runs.length === 0 ? (
          <div style={{ padding: '18px 12px', textAlign: 'center', fontSize: 12, color: 'var(--ink-secondary)' }}>
            Chưa có lượt chạy nào. Dán 1 link TikTok ở Bước 1 để bắt đầu.
          </div>
        ) : (
          runs.map((run) => {
            const meta = getRunStatusMeta(run);
            return (
              <div key={run.id} className="recent-row">
                <button
                  type="button"
                  className="recent-row-main"
                  onClick={() => {
                    onOpenRun(run);
                    hidePopover();
                  }}
                >
                  <span className="recent-row-title">{formatRunTitle(run)}</span>
                  <span className="recent-row-meta">
                    <span className={`pill ${meta.tone}`}>{meta.label}</span>
                    <span className="tabular-nums">B{run.step}</span>
                    <span>{formatRelativeTime(run.updated_at || run.created_at)}</span>
                  </span>
                </button>
                {run.status === 'failed' && run.interrupted && !run.active && (
                  <button
                    type="button"
                    className="btn-quiet"
                    onClick={(ev) => {
                      ev.stopPropagation();
                      onResumeRun(run.id);
                      hidePopover();
                    }}
                  >
                    <PlayIcon size={11} />
                    <span>Tiếp tục</span>
                  </button>
                )}
              </div>
            );
          })
        )}
      </div>
    </>
  );

  if (supportsNativePopover) {
    return (
      <div className="recent-popover-anchor" ref={anchorRef}>
        <button
          type="button"
          className="toolbar-pill"
          onClick={onRefresh}
          {...({ popovertarget: POPOVER_ID } as Record<string, string>)}
        >
          <ClockIcon size={14} />
          <span>Gần đây</span>
          {runs.length > 0 && <span className="tabular-nums" style={{ color: 'var(--ink-secondary)' }}>{runs.length}</span>}
        </button>
        <div
          ref={popoverRef}
          id={POPOVER_ID}
          className="recent-popover"
          aria-label="Lượt chạy gần đây"
          {...({ popover: 'auto' } as Record<string, string>)}
        >
          {renderPanelContent()}
        </div>
      </div>
    );
  }

  return (
    <div className="recent-popover-anchor" ref={anchorRef}>
      <button
        type="button"
        className="toolbar-pill"
        aria-expanded={fallbackOpen}
        onClick={() => {
          const next = !fallbackOpen;
          setFallbackOpen(next);
          if (next) onRefresh();
        }}
      >
        <ClockIcon size={14} />
        <span>Gần đây</span>
        {runs.length > 0 && <span className="tabular-nums" style={{ color: 'var(--ink-secondary)' }}>{runs.length}</span>}
      </button>
      {fallbackOpen && (
        <div className="recent-popover-fallback" role="region" aria-label="Lượt chạy gần đây">
          {renderPanelContent()}
        </div>
      )}
    </div>
  );
}
