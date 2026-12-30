import { useEffect, useState, type ReactNode } from 'react';
import {
  installAsrModels,
  installMissingTools,
  launchGflowLogin,
  normalizeVoicePreset,
  updateSettings,
} from '../api/client';
import type { AppSettings, AsrMode, PreflightResult, RunMode, VideoModel } from '../types';
import { CheckCircleIcon, DownloadIcon, RefreshIcon } from './Icons';

interface ConnectionsViewProps {
  preflight: PreflightResult | null;
  settings: AppSettings | null;
  refreshing: boolean;
  onRefreshPreflight: () => Promise<void>;
  onPreflightUpdated?: (next: PreflightResult) => void;
  onSettingsUpdated: (next: AppSettings) => void;
}

interface ToolStatusCard {
  name: string;
  ok: boolean;
  detail: string;
  hint: string;
  errorDetail?: string | null;
  actionLabel?: string;
  onAction?: () => void;
  actionBusy?: boolean;
  optional?: boolean;
  extraContent?: ReactNode;
}

const DEFAULT_TINYASR_LANGS = [
  { code: 'vi', label: 'Tiếng Việt', installed: false, size_mb: 35.1 },
  { code: 'en', label: 'Tiếng Anh', installed: false, size_mb: 33.4 },
  { code: 'zh', label: 'Tiếng Trung', installed: false, size_mb: 37.2 },
];

export function ConnectionsView({
  preflight,
  settings,
  refreshing,
  onRefreshPreflight,
  onPreflightUpdated,
  onSettingsUpdated,
}: ConnectionsViewProps) {
  const [profileName, setProfileName] = useState(settings?.default_profile ?? 'default');
  const [videoModel, setVideoModel] = useState<VideoModel>(settings?.default_video_model ?? 'omni-1.2');
  const [voiceId, setVoiceId] = useState(normalizeVoicePreset(settings?.default_voice_id));
  const [asrMode, setAsrMode] = useState<AsrMode>(settings?.asr_mode ?? 'parallel');
  const [burnSubtitles, setBurnSubtitles] = useState<boolean>(settings?.burn_subtitles ?? true);
  const [agyModel, setAgyModel] = useState(settings?.agy_model ?? '');
  const [runMode, setRunMode] = useState<RunMode>(settings?.default_run_mode ?? 'auto');
  const [useCookies, setUseCookies] = useState(Boolean(settings?.use_chrome_cookies));
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [installingTools, setInstallingTools] = useState(false);
  const [installingAsr, setInstallingAsr] = useState(false);
  const [launchingLogin, setLaunchingLogin] = useState(false);
  const [toolNotice, setToolNotice] = useState<string | null>(null);
  const [toolError, setToolError] = useState<string | null>(null);

  useEffect(() => {
    if (!settings) return;
    setProfileName(settings.default_profile);
    setVideoModel(settings.default_video_model);
    setVoiceId(normalizeVoicePreset(settings.default_voice_id));
    setAsrMode(settings.asr_mode ?? 'parallel');
    setBurnSubtitles(settings.burn_subtitles ?? true);
    setAgyModel(settings.agy_model);
    setRunMode(settings.default_run_mode);
    setUseCookies(settings.use_chrome_cookies);
  }, [settings]);

  const hasMissingMediaTools = Boolean(
    preflight &&
      (!preflight.ffmpeg?.installed ||
        !preflight.ffprobe?.installed ||
        !preflight.yt_dlp?.installed),
  );

  const handleInstallTools = async () => {
    setInstallingTools(true);
    setToolNotice(null);
    setToolError(null);
    try {
      const updated = await installMissingTools();
      onPreflightUpdated?.(updated);
      const list = updated.installed_tools ?? [];
      setToolNotice(
        list.length > 0
          ? `Đã tự động tải và cài đặt: ${list.join(', ')}.`
          : 'Tất cả công cụ media (ffmpeg, ffprobe, yt-dlp) đã sẵn sàng.',
      );
    } catch (err) {
      setToolError(
        err instanceof Error ? err.message : 'Không thể tự động tải bộ công cụ media.',
      );
    } finally {
      setInstallingTools(false);
    }
  };

  const handleInstallAsr = async (languages: string[]) => {
    setInstallingAsr(true);
    setToolNotice(null);
    setToolError(null);
    try {
      const updated = await installAsrModels(languages);
      onPreflightUpdated?.(updated);
      const installed = updated.installed_asr_models ?? [];
      setToolNotice(
        installed.length > 0
          ? `Đã tải và xác thực gói tinyasr: ${installed.join(', ')}.`
          : 'Các gói mô hình lời thoại (tinyasr) đã sẵn sàng.',
      );
    } catch (err) {
      setToolError(
        err instanceof Error ? err.message : 'Không thể tải gói mô hình tinyasr.',
      );
    } finally {
      setInstallingAsr(false);
    }
  };

  const handleGflowLogin = async () => {
    setLaunchingLogin(true);
    setToolNotice(null);
    setToolError(null);
    try {
      const cleanProfile = profileName.trim() || 'default';
      const res = await launchGflowLogin(cleanProfile);
      setToolNotice(res.message);
    } catch (err) {
      setToolError(
        err instanceof Error ? err.message : 'Không thể khởi chạy đăng nhập Google Flow.',
      );
    } finally {
      setLaunchingLogin(false);
    }
  };

  const gflowNeedsLogin = Boolean(preflight?.gflow?.installed && !preflight?.gflow?.authenticated);

  const tinyasrInfo = preflight?.tinyasr;
  const tinyasrLangs =
    tinyasrInfo?.available_languages && tinyasrInfo.available_languages.length > 0
      ? tinyasrInfo.available_languages
      : DEFAULT_TINYASR_LANGS;
  const installedLangSet = new Set(tinyasrInfo?.installed_languages ?? []);
  const isLangInstalled = (code: string) =>
    installedLangSet.has(code) || Boolean(tinyasrLangs.find((l) => l.code === code)?.installed);
  const hasVi = isLangInstalled('vi');
  const missingTinyAsrLangs = ['vi', 'en', 'zh'].filter((code) => !isLangInstalled(code));
  const tinyasrReady = Boolean(tinyasrInfo?.core_ready && (tinyasrInfo.installed_languages?.length ?? 0) > 0);
  const savedAsrMode = settings?.asr_mode ?? tinyasrInfo?.mode;
  const tinyasrEnabled = savedAsrMode
    ? savedAsrMode !== 'off'
    : Boolean(tinyasrInfo?.enabled ?? asrMode !== 'off');

  const cards: ToolStatusCard[] = [
    {
      name: 'gflow-cli',
      ok: Boolean(preflight?.gflow?.installed && preflight?.gflow?.authenticated),
      detail: preflight?.gflow?.installed
        ? preflight.gflow.authenticated
          ? 'Đã đăng nhập Google Flow'
          : 'Đã cài nhưng chưa đăng nhập'
        : 'Chưa cài đặt',
      hint: 'gflow auth login --browser chrome',
      errorDetail: gflowNeedsLogin ? preflight?.gflow?.error : null,
      actionLabel: gflowNeedsLogin ? 'Đăng nhập Google Flow' : undefined,
      onAction: gflowNeedsLogin ? () => void handleGflowLogin() : undefined,
      actionBusy: launchingLogin,
    },
    {
      name: 'agy CLI',
      ok: Boolean(preflight?.agy?.installed),
      detail: preflight?.agy?.installed ? (preflight.agy.version || 'Đã sẵn sàng') : 'Chưa cài đặt',
      hint: 'Kiểm tra: agy --version',
    },
    {
      name: 'ffmpeg',
      ok: Boolean(preflight?.ffmpeg?.installed),
      detail: preflight?.ffmpeg?.installed ? 'Sẵn sàng ghép H.264/AAC (1-pass)' : 'Thiếu trên PATH',
      hint: preflight?.ffmpeg?.installed
        ? (preflight.ffmpeg.path || 'brew install ffmpeg')
        : 'Bấm "Tự động cài công cụ thiếu" ở góc trên',
    },
    {
      name: 'ffprobe',
      ok: Boolean(preflight?.ffprobe?.installed),
      detail: preflight?.ffprobe?.installed ? 'Sẵn sàng đọc thông số' : 'Thiếu trên PATH',
      hint: preflight?.ffprobe?.installed
        ? (preflight.ffprobe.path || 'Đi kèm gói ffmpeg')
        : 'Bấm "Tự động cài công cụ thiếu" ở góc trên',
    },
    {
      name: 'yt-dlp',
      ok: Boolean(preflight?.yt_dlp?.installed),
      detail: preflight?.yt_dlp?.installed ? (preflight.yt_dlp.path || 'Sẵn sàng') : 'Chưa cài đặt',
      hint: preflight?.yt_dlp?.installed
        ? 'Sẵn sàng tải video mẫu TikTok'
        : 'Bấm "Tự động cài công cụ thiếu" ở góc trên',
    },
    {
      name: 'native-audio',
      ok: preflight?.native_audio?.enabled ?? true,
      detail: 'Tạo sẵn âm thanh gốc từ omni-1.2 / veo-lite',
      hint: 'Không cần cài đặt Python hay edge-tts',
    },
    {
      name: 'forensics-rs',
      ok: preflight?.forensics_engine?.installed ?? true,
      detail: 'Tích hợp sẵn Pure Rust (DSP + chuyển động + đối chiếu)',
      hint: 'Không cần cài Python hay rea-video',
    },
    {
      name: 'tinyasr',
      ok: tinyasrReady,
      optional: true,
      detail: `${tinyasrInfo?.core_ready ? 'VAD + LID sẵn sàng' : 'Chưa tải lõi VAD + LID'}${!tinyasrEnabled ? ' · Đang tắt' : ''}`,
      hint: tinyasrInfo?.models_dir || 'Lưu cục bộ trong thư mục dữ liệu ứng dụng',
      extraContent: (
        <>
          <div className="tinyasr-lang-pills" aria-label="Gói ngôn ngữ tinyasr">
            {['vi', 'en', 'zh'].map((code) => {
              const installed = isLangInstalled(code);
              const meta = tinyasrLangs.find((l) => l.code === code);
              return (
                <span
                  key={code}
                  className={`pill ${installed ? 'pill-green' : 'pill-neutral'}`}
                  title={meta ? `${meta.label} (~${meta.size_mb.toFixed(1)} MB)` : code.toUpperCase()}
                >
                  {code.toUpperCase()}
                  {installed ? ' ✓' : ''}
                </span>
              );
            })}
          </div>
          {missingTinyAsrLangs.length > 0 && (
            <div className="tinyasr-actions">
              {!hasVi && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ height: 26, fontSize: 11.5, padding: '0 9px' }}
                  disabled={installingAsr || installingTools || refreshing}
                  onClick={() => void handleInstallAsr(['vi'])}
                >
                  {installingAsr ? 'Đang tải...' : 'Tải gói VI (~41 MB)'}
                </button>
              )}
              <button
                type="button"
                className="btn-quiet"
                style={{ height: 26, fontSize: 11.5, padding: '0 9px' }}
                disabled={installingAsr || installingTools || refreshing}
                onClick={() => void handleInstallAsr(missingTinyAsrLangs)}
              >
                {installingAsr ? 'Đang tải...' : 'Tải đủ VI + EN + ZH (~111 MB)'}
              </button>
            </div>
          )}
        </>
      ),
    },
  ];

  const handleSave = async (ev: React.FormEvent) => {
    ev.preventDefault();
    setSaving(true);
    setNotice(null);
    setError(null);
    try {
      const cleanProfile = profileName.trim() || 'default';
      const existingProfiles = settings?.profiles ?? ['default'];
      const profiles = existingProfiles.includes(cleanProfile)
        ? existingProfiles
        : [...existingProfiles, cleanProfile];
      const saved = await updateSettings({
        profiles,
        default_profile: cleanProfile,
        default_video_model: videoModel,
        default_voice_id: voiceId,
        asr_mode: asrMode,
        burn_subtitles: burnSubtitles,
        agy_model: agyModel.trim(),
        default_run_mode: runMode,
        use_chrome_cookies: useCookies,
      });
      onSettingsUpdated(saved);
      setNotice('Đã lưu cấu hình mặc định.');
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Không thể lưu cấu hình.');
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className="view-split" aria-label="Kiểm tra kết nối công cụ và cài đặt mặc định">
      <div className="view-panel">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
          <div>
            <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>Trạng thái công cụ cục bộ</h2>
            <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--ink-secondary)' }}>
              Cần <code className="mono">gflow-cli</code> + <code className="mono">agy</code> để chạy chế độ Tự động; chế độ Demo chạy không cần đăng nhập.
            </p>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
            {hasMissingMediaTools && (
              <button
                type="button"
                className="btn-primary"
                disabled={installingTools || installingAsr || refreshing}
                onClick={() => void handleInstallTools()}
              >
                <DownloadIcon size={13} />
                <span>{installingTools ? 'Đang tải ffmpeg / yt-dlp...' : 'Tự động cài công cụ thiếu'}</span>
              </button>
            )}
            <button
              type="button"
              className="btn-secondary"
              disabled={refreshing || installingTools || installingAsr}
              onClick={() => void onRefreshPreflight()}
            >
              <RefreshIcon size={13} />
              <span>{refreshing ? 'Đang quét...' : 'Kiểm tra lại'}</span>
            </button>
          </div>
        </div>

        {toolNotice && (
          <div className="banner banner-green" role="status">
            <CheckCircleIcon size={14} />
            <span>{toolNotice}</span>
          </div>
        )}
        {toolError && (
          <div className="banner banner-red" role="alert">
            <span>{toolError}</span>
          </div>
        )}

        <div className="scroll-region" style={{ flex: 1, minHeight: 0 }}>
          <div className="check-grid">
            {cards.map((card) => (
              <div key={card.name} className="check-card">
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
                  <strong className="mono" style={{ fontSize: 12.5 }}>{card.name}</strong>
                  <span className={`pill ${card.ok ? 'pill-green' : card.optional ? 'pill-neutral' : 'pill-amber'}`}>
                    {card.ok ? 'Sẵn sàng' : card.optional ? 'Tùy chọn' : 'Cần kiểm tra'}
                  </span>
                </div>
                <div style={{ fontSize: 12, color: 'var(--ink)' }}>{card.detail}</div>
                <div className="mono" style={{ fontSize: 10.5, color: 'var(--ink-secondary)', wordBreak: 'break-all' }}>
                  {card.hint}
                </div>
                {card.extraContent}
                {card.errorDetail && (
                  <div className="mono" style={{ fontSize: 10.5, color: 'var(--danger, #c93b2b)', wordBreak: 'break-word' }}>
                    {card.errorDetail}
                  </div>
                )}
                {card.actionLabel && card.onAction && (
                  <div style={{ marginTop: 4 }}>
                    <button
                      type="button"
                      className="btn-secondary"
                      style={{ height: 26, fontSize: 11.5, padding: '0 10px' }}
                      disabled={card.actionBusy}
                      onClick={card.onAction}
                    >
                      {card.actionBusy ? 'Đang mở Chrome...' : card.actionLabel}
                    </button>
                  </div>
                )}
              </div>
            ))}
          </div>
        </div>
      </div>

      <form className="view-panel" onSubmit={handleSave}>
        <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>Cài đặt mặc định</h2>

        <div>
          <label htmlFor="cfg-profile" className="field-label">Chrome profile (gflow)</label>
          <input
            id="cfg-profile"
            type="text"
            className="input mono"
            value={profileName}
            onChange={(e) => setProfileName(e.target.value)}
          />
        </div>

        <div>
          <label htmlFor="cfg-video-model" className="field-label">Model video mặc định</label>
          <select
            id="cfg-video-model"
            className="select"
            value={videoModel}
            onChange={(e) => setVideoModel(e.target.value as VideoModel)}
          >
            <option value="omni-1.2">omni-1.2 (3–15s · âm thanh gốc)</option>
            <option value="veo-lite">veo-lite (8s nhanh · âm thanh gốc)</option>
          </select>
        </div>

        <div>
          <label htmlFor="cfg-voice" className="field-label">Âm thanh &amp; giọng gốc trong video</label>
          <select
            id="cfg-voice"
            className="select"
            value={voiceId}
            onChange={(e) => setVoiceId(e.target.value)}
          >
            <option value="vi_female_natural">Giọng nữ tự nhiên + âm thanh gốc (VN)</option>
            <option value="vi_male_natural">Giọng nam rõ chữ + âm thanh gốc (VN)</option>
            <option value="asmr_no_voice">Chỉ âm thanh ASMR sản phẩm (Không thoại)</option>
          </select>
        </div>

        <div>
          <label htmlFor="cfg-asr-mode" className="field-label">Phân tích lời thoại (tinyasr)</label>
          <select
            id="cfg-asr-mode"
            name="asr_mode"
            className="select"
            value={asrMode}
            onChange={(e) => setAsrMode(e.target.value as AsrMode)}
          >
            <option value="parallel">Song song cùng AI (mặc định)</option>
            <option value="fast_offload">Ưu tiên nhanh &amp; nhẹ (fast_offload)</option>
            <option value="off">Tắt phân tích lời thoại</option>
          </select>
        </div>

        <div>
          <label htmlFor="cfg-agy-model" className="field-label">Model agy CLI (để trống = tự chọn)</label>
          <input
            id="cfg-agy-model"
            type="text"
            className="input mono"
            placeholder="Mặc định theo tài khoản"
            value={agyModel}
            onChange={(e) => setAgyModel(e.target.value)}
          />
        </div>

        <div>
          <label htmlFor="cfg-run-mode" className="field-label">Chế độ chạy mặc định</label>
          <select
            id="cfg-run-mode"
            className="select"
            value={runMode}
            onChange={(e) => setRunMode(e.target.value as RunMode)}
          >
            <option value="auto">Tự động (gflow + agy)</option>
            <option value="demo">Demo nhanh (không tốn credit)</option>
          </select>
        </div>

        <label className="checkbox-row" style={{ fontSize: 12.5 }}>
          <input
            type="checkbox"
            checked={burnSubtitles}
            onChange={(e) => setBurnSubtitles(e.target.checked)}
          />
          <span>Đóng phụ đề tiếng Việt (.ass) lên video</span>
        </label>

        <label className="checkbox-row" style={{ fontSize: 12.5 }}>
          <input
            type="checkbox"
            checked={useCookies}
            onChange={(e) => setUseCookies(e.target.checked)}
          />
          <span>Dùng cookie trình duyệt khi yt-dlp bị chặn</span>
        </label>

        {notice && (
          <div className="banner banner-green" role="status">
            <CheckCircleIcon size={14} />
            <span>{notice}</span>
          </div>
        )}
        {error && (
          <div className="banner banner-red" role="alert">
            <span>{error}</span>
          </div>
        )}

        <button type="submit" className="btn-primary" style={{ marginTop: 'auto' }} disabled={saving}>
          {saving ? 'Đang lưu...' : 'Lưu cài đặt'}
        </button>
      </form>
    </section>
  );
}
