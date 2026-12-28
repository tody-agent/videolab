import type { PreflightResult, RunSummary, SidebarView, StudioStep } from '../types';
import { MoonIcon, SunIcon } from './Icons';
import { RecentRunsPopover } from './RecentRunsPopover';

interface TopStepperBarProps {
  activeView: SidebarView;
  activeStep: StudioStep;
  hasRun: boolean;
  onSelectStep: (step: StudioStep) => void;
  onOpenConnections: () => void;
  recentRuns: RunSummary[];
  onRefreshRuns: () => void;
  onOpenRun: (run: RunSummary) => void;
  onResumeRun: (runId: string) => void;
  preflight: PreflightResult | null;
  renderedTheme: 'light' | 'dark';
  onToggleTheme: () => void;
}

const STEPS: Array<{ id: StudioStep; label: string }> = [
  { id: 1, label: '1. Nhập link' },
  { id: 2, label: '2. Học & Kịch bản' },
  { id: 3, label: '3. Bảng cảnh' },
  { id: 4, label: '4. Kiểm duyệt & Xuất' },
];

const VIEW_TITLES: Record<SidebarView, string> = {
  studio: 'Tạo Video Affiliate',
  characters: 'Kho Nhân Vật',
  library: 'Kho Xu Hướng & Quy tắc QA',
  connections: 'Kết nối & Tín dụng',
};

export function TopStepperBar({
  activeView,
  activeStep,
  hasRun,
  onSelectStep,
  onOpenConnections,
  recentRuns,
  onRefreshRuns,
  onOpenRun,
  onResumeRun,
  preflight,
  renderedTheme,
  onToggleTheme,
}: TopStepperBarProps) {
  const ready = Boolean(preflight?.gflow?.installed && preflight?.gflow?.authenticated && preflight?.agy?.installed);
  const statusTone = ready ? 'green' : preflight?.ffmpeg?.installed ? 'amber' : 'red';
  const statusLabel = ready ? 'Sẵn sàng' : 'Demo / Kiểm tra CLI';

  return (
    <header className="topbar">
      <div className="topbar-title-group">
        {activeView === 'studio' ? (
          <div
            className="segmented-control"
            role="tablist"
            aria-label="4 bước sản xuất video Affiliate"
          >
            {STEPS.map((step) => {
              const selected = activeStep === step.id;
              const disabled = step.id > 1 && !hasRun;
              return (
                <button
                  key={step.id}
                  type="button"
                  role="tab"
                  aria-selected={selected}
                  disabled={disabled}
                  className={`seg-btn${selected ? ' is-active' : ''}`}
                  onClick={() => onSelectStep(step.id)}
                >
                  <span>{step.label}</span>
                </button>
              );
            })}
          </div>
        ) : (
          <h1 className="topbar-heading">{VIEW_TITLES[activeView]}</h1>
        )}
      </div>

      <div className="topbar-actions">
        <RecentRunsPopover
          runs={recentRuns}
          onRefresh={onRefreshRuns}
          onOpenRun={onOpenRun}
          onResumeRun={onResumeRun}
        />

        <button
          type="button"
          className="toolbar-pill"
          onClick={onOpenConnections}
          aria-label="Kiểm tra trạng thái động cơ và tín dụng"
        >
          <span className={`status-dot ${statusTone}`} aria-hidden="true" />
          <span>{statusLabel}</span>
        </button>

        <button
          type="button"
          className="icon-btn"
          onClick={onToggleTheme}
          aria-label={renderedTheme === 'dark' ? 'Chuyển sang giao diện sáng' : 'Chuyển sang giao diện tối'}
          title={renderedTheme === 'dark' ? 'Giao diện sáng' : 'Giao diện tối'}
        >
          {renderedTheme === 'dark' ? <SunIcon size={15} /> : <MoonIcon size={15} />}
        </button>
      </div>
    </header>
  );
}
