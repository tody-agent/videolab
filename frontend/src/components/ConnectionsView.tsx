import { useEffect, useState } from 'react';
import { normalizeVoicePreset, updateSettings } from '../api/client';
import type { AppSettings, PreflightResult, RunMode, VideoModel } from '../types';
import { CheckCircleIcon, RefreshIcon } from './Icons';

interface ConnectionsViewProps {
  preflight: PreflightResult | null;
  settings: AppSettings | null;
  refreshing: boolean;
  onRefreshPreflight: () => Promise<void>;
  onSettingsUpdated: (next: AppSettings) => void;
}

interface ToolStatusCard {
  name: string;
  ok: boolean;
  detail: string;
  hint: string;
  optional?: boolean;
}

export function ConnectionsView({
  preflight,
  settings,
  refreshing,
  onRefreshPreflight,
  onSettingsUpdated,
}: ConnectionsViewProps) {
  const [profileName, setProfileName] = useState(settings?.default_profile ?? 'default');
  const [videoModel, setVideoModel] = useState<VideoModel>(settings?.default_video_model ?? 'omni-1.2');
  const [voiceId, setVoiceId] = useState(normalizeVoicePreset(settings?.default_voice_id));
  const [burnSubtitles, setBurnSubtitles] = useState<boolean>(settings?.burn_subtitles ?? true);
  const [agyModel, setAgyModel] = useState(settings?.agy_model ?? '');
  const [runMode, setRunMode] = useState<RunMode>(settings?.default_run_mode ?? 'auto');
  const [useCookies, setUseCookies] = useState(Boolean(settings?.use_chrome_cookies));
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!settings) return;
    setProfileName(settings.default_profile);
    setVideoModel(settings.default_video_model);
    setVoiceId(normalizeVoicePreset(settings.default_voice_id));
    setBurnSubtitles(settings.burn_subtitles ?? true);
    setAgyModel(settings.agy_model);
    setRunMode(settings.default_run_mode);
    setUseCookies(settings.use_chrome_cookies);
  }, [settings]);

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
      hint: 'brew install ffmpeg / apt install ffmpeg',
    },
    {
      name: 'ffprobe',
      ok: Boolean(preflight?.ffprobe?.installed),
      detail: preflight?.ffprobe?.installed ? 'Sẵn sàng đọc thông số' : 'Thiếu trên PATH',
      hint: 'Đi kèm gói ffmpeg',
    },
    {
      name: 'yt-dlp',
      ok: Boolean(preflight?.yt_dlp?.installed),
      detail: preflight?.yt_dlp?.installed ? (preflight.yt_dlp.path || 'Sẵn sàng') : 'Chưa cài đặt',
      hint: 'brew install yt-dlp / winget install yt-dlp.yt-dlp',
    },
    {
      name: 'native-audio',
      ok: preflight?.native_audio?.enabled ?? true,
      detail: 'Tạo sẵn âm thanh gốc từ omni-1.2 / veo-lite',
      hint: 'Không cần cài đặt Python hay edge-tts',
    },
    {
      name: 'rea-video',
      ok: Boolean(preflight?.rea_video?.installed),
      detail: preflight?.rea_video?.installed ? 'Đã cài (tách cảnh nâng cao)' : 'Tùy chọn · đang dùng ffmpeg scdet',
      hint: 'Không bắt buộc',
      optional: true,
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
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
          <div>
            <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>Trạng thái công cụ cục bộ</h2>
            <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--ink-secondary)' }}>
              Cần <code className="mono">gflow-cli</code> + <code className="mono">agy</code> để chạy chế độ Tự động; chế độ Demo chạy không cần đăng nhập.
            </p>
          </div>
          <button type="button" className="btn-secondary" disabled={refreshing} onClick={onRefreshPreflight}>
            <RefreshIcon size={13} />
            <span>{refreshing ? 'Đang quét...' : 'Kiểm tra lại'}</span>
          </button>
        </div>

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
                <div className="mono" style={{ fontSize: 10.5, color: 'var(--ink-secondary)' }}>{card.hint}</div>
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
            <option value="omni-1.2">omni-1.2 (Linh hoạt 3–15s · có âm thanh gốc)</option>
            <option value="veo-lite">veo-lite (Nhanh · 8s có âm thanh gốc)</option>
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
