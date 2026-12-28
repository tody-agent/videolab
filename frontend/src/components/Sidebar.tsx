import type { PreflightResult, SidebarView } from '../types';
import { BookIcon, PersonIcon, SlidersIcon, SparklesIcon } from './Icons';

interface SidebarProps {
  activeView: SidebarView;
  onSelectView: (view: SidebarView) => void;
  charactersCount: number;
  formulasCount: number;
  preflight: PreflightResult | null;
}

function getCreditsLabel(preflight: PreflightResult | null): string | null {
  const c = preflight?.gflow?.credits;
  if (typeof c === 'number') return `${c.toLocaleString('vi-VN')} cr`;
  if (c && typeof c === 'object') {
    const val = (c as Record<string, unknown>).balance ?? (c as Record<string, unknown>).credits ?? (c as Record<string, unknown>).remaining;
    if (typeof val === 'number') return `${val.toLocaleString('vi-VN')} cr`;
  }
  return null;
}

export function Sidebar({
  activeView,
  onSelectView,
  charactersCount,
  formulasCount,
  preflight,
}: SidebarProps) {
  const gflowReady = Boolean(preflight?.gflow?.installed && preflight?.gflow?.authenticated);
  const agyReady = Boolean(preflight?.agy?.installed);
  const dotColor = gflowReady && agyReady ? 'green' : preflight?.ffmpeg?.installed ? 'amber' : 'red';
  const statusText = gflowReady && agyReady
    ? 'gflow · Sẵn sàng'
    : preflight?.demo_mode
      ? 'Chế độ Demo'
      : 'Chưa đủ kết nối CLI';
  const creditsLabel = getCreditsLabel(preflight);

  const items: Array<{ id: SidebarView; label: string; icon: JSX.Element; count?: number }> = [
    { id: 'studio', label: 'Tạo Video Affiliate', icon: <SparklesIcon size={16} /> },
    { id: 'characters', label: 'Kho Nhân Vật', icon: <PersonIcon size={16} />, count: charactersCount },
    { id: 'library', label: 'Kho Xu Hướng', icon: <BookIcon size={16} />, count: formulasCount },
    { id: 'connections', label: 'Kết nối & Tín dụng', icon: <SlidersIcon size={16} /> },
  ];

  return (
    <aside className="sidebar" aria-label="Điều hướng chính">
      <div>
        <div className="brand-lockup">
          <div className="brand-mark" aria-hidden="true">
            <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor">
              <path d="M7.5 5.2a1 1 0 0 1 1.5-.86l10.8 6.8a1 1 0 0 1 0 1.72L9 19.66a1 1 0 0 1-1.5-.86V5.2z" />
            </svg>
          </div>
          <div>
            <div className="brand-title">VideoLab</div>
            <div className="brand-subtitle">Affiliate Studio</div>
          </div>
        </div>

        <nav className="sidebar-nav" aria-label="Danh mục chức năng">
          {items.map((item) => {
            const isActive = activeView === item.id;
            return (
              <button
                key={item.id}
                type="button"
                className={`sidebar-item${isActive ? ' is-active' : ''}`}
                aria-current={isActive ? 'page' : undefined}
                onClick={() => onSelectView(item.id)}
              >
                <span className="sidebar-item-left">
                  {item.icon}
                  <span className="sidebar-item-label">{item.label}</span>
                </span>
                {typeof item.count === 'number' && (
                  <span className="sidebar-count tabular-nums">{item.count}</span>
                )}
              </button>
            );
          })}
        </nav>
      </div>

      <div className="sidebar-footer">
        <button
          type="button"
          className="engine-card"
          onClick={() => onSelectView('connections')}
          aria-label="Mở cài đặt Kết nối & Tín dụng"
        >
          <span className="engine-card-row">
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
              <span className={`status-dot ${dotColor}`} aria-hidden="true" />
              <span>{statusText}</span>
            </span>
          </span>
          <span className="engine-card-meta">
            <span>Profile: {preflight?.profile || 'default'}</span>
            <span className="tabular-nums mono">{creditsLabel ?? (agyReady ? 'agy OK' : 'Demo OK')}</span>
          </span>
        </button>
      </div>
    </aside>
  );
}
