import { useEffect, useMemo, useRef, useState } from 'react';
import type {
  CharacterMode,
  CharacterProfile,
  CreateRunPayload,
  PreflightResult,
  RunMode,
  TrendFormula,
} from '../types';
import {
  AlertIcon,
  ArrowRightIcon,
  LinkIcon,
  UploadIcon,
  XIcon,
} from './Icons';

interface Step1InputProps {
  characters: CharacterProfile[];
  pinnedFormula: TrendFormula | null;
  onClearPinnedFormula: () => void;
  defaultRunMode: RunMode;
  preflight?: PreflightResult | null;
  onOpenConnections?: () => void;
  submitting: boolean;
  error: string | null;
  onSubmit: (payload: CreateRunPayload) => Promise<void>;
}

const SAMPLE_TIKTOK_URL = 'https://www.tiktok.com/@beautyreview.vn/video/745291038472';

export function Step1Input({
  characters,
  pinnedFormula,
  onClearPinnedFormula,
  defaultRunMode,
  preflight = null,
  onOpenConnections,
  submitting,
  error,
  onSubmit,
}: Step1InputProps) {
  const [sourceUrl, setSourceUrl] = useState('');
  const [uploadedVideo, setUploadedVideo] = useState<File | null>(null);
  const [runMode, setRunMode] = useState<RunMode>(defaultRunMode);
  const [characterSelection, setCharacterSelection] = useState<string>('auto_pov');
  const [productPhotos, setProductPhotos] = useState<File[]>([]);
  const [productNote, setProductNote] = useState('');
  const [extraNote, setExtraNote] = useState('');
  const [pauseAtStep3, setPauseAtStep3] = useState(false);
  const [localError, setLocalError] = useState<string | null>(null);

  const videoInputRef = useRef<HTMLInputElement | null>(null);
  const photoInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    setRunMode(defaultRunMode);
  }, [defaultRunMode]);

  const photoPreviews = useMemo(
    () =>
      productPhotos.map((file) => ({
        name: file.name,
        url: typeof URL !== 'undefined' && URL.createObjectURL ? URL.createObjectURL(file) : '',
      })),
    [productPhotos],
  );

  useEffect(() => {
    return () => {
      if (typeof URL !== 'undefined' && URL.revokeObjectURL) {
        photoPreviews.forEach((p) => {
          if (p.url) URL.revokeObjectURL(p.url);
        });
      }
    };
  }, [photoPreviews]);

  const handlePhotoChange = (ev: React.ChangeEvent<HTMLInputElement>) => {
    const files = Array.from(ev.target.files ?? []);
    if (!files.length) return;
    setLocalError(null);
    setProductPhotos((prev) => {
      const merged = [...prev, ...files];
      if (merged.length > 4) {
        setLocalError('Tối đa 4 ảnh sản phẩm mỗi lượt chạy.');
        return merged.slice(0, 4);
      }
      return merged;
    });
    ev.target.value = '';
  };

  const handleRemovePhoto = (index: number) => {
    setProductPhotos((prev) => prev.filter((_, i) => i !== index));
  };

  const handleFormSubmit = async (ev: React.FormEvent) => {
    ev.preventDefault();
    setLocalError(null);

    const trimmedUrl = sourceUrl.trim();
    const canSkipUrl = Boolean(pinnedFormula && productPhotos.length > 0);
    if (!trimmedUrl && !uploadedVideo && !canSkipUrl) {
      setLocalError('Vui lòng dán 1 link TikTok mẫu hoặc tải lên file video .mp4.');
      return;
    }

    let characterMode: CharacterMode = 'auto_pov';
    let characterId: string | null = null;
    if (characterSelection === 'auto_synth') {
      characterMode = 'auto_synth';
    } else if (characterSelection.startsWith('saved:')) {
      characterMode = 'saved';
      characterId = characterSelection.slice('saved:'.length);
    }

    await onSubmit({
      source_url: trimmedUrl,
      uploaded_video: uploadedVideo,
      custom_product_photos: productPhotos,
      custom_product_note: productNote.trim(),
      character_mode: characterMode,
      character_id: characterId,
      extra_note: extraNote.trim(),
      pinned_formula_id: pinnedFormula?.id ?? null,
      pause_at_step3: pauseAtStep3,
      run_mode: runMode,
    });
  };

  const displayError = localError || error;
  const missingFfmpeg = preflight !== null && !preflight.ffmpeg?.installed;
  const missingIssues: string[] = [];
  if (preflight !== null) {
    if (missingFfmpeg) {
      missingIssues.push('ffmpeg chưa có trên PATH');
    }
    if (runMode === 'auto') {
      if (!preflight.gflow?.installed) {
        missingIssues.push('gflow-cli chưa cài đặt');
      } else if (!preflight.gflow?.authenticated) {
        missingIssues.push('gflow-cli chưa đăng nhập');
      }
      if (!preflight.agy?.installed) {
        missingIssues.push('agy CLI chưa cài đặt');
      }
    }
  }
  const showReadinessHint = missingIssues.length > 0;

  return (
    <section className="step1-wrap" aria-labelledby="step1-heading">
      <div className="step1-hero">
        <h1 id="step1-heading">Tạo video Affiliate từ 1 link TikTok</h1>
        <p>
          Học công thức giữ chân song song, khóa đúng nhãn &amp; tỷ lệ sản phẩm và kiểm duyệt TikTok Shop trước khi xuất.
        </p>
      </div>

      <form className="composer-card" onSubmit={handleFormSubmit} noValidate>
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8, flexWrap: 'wrap' }}>
          <div className="segmented-control" role="group" aria-label="Chế độ chạy">
            <button
              type="button"
              aria-pressed={runMode === 'auto'}
              className={`seg-btn${runMode === 'auto' ? ' is-active' : ''}`}
              onClick={() => setRunMode('auto')}
            >
              Tự động
            </button>
            <button
              type="button"
              aria-pressed={runMode === 'demo'}
              className={`seg-btn${runMode === 'demo' ? ' is-active' : ''}`}
              onClick={() => setRunMode('demo')}
            >
              Demo nhanh
            </button>
          </div>
          <span style={{ fontSize: 11.5, color: 'var(--ink-secondary)' }}>
            {runMode === 'demo' ? 'Không tốn credit · dữ liệu mô phỏng nội bộ' : 'Dùng gflow-cli + agy CLI cục bộ'}
          </span>
        </div>

        {pinnedFormula && (
          <div className="pinned-chip" role="status">
            <span>Công thức đã ghim: {pinnedFormula.title}</span>
            <button
              type="button"
              onClick={onClearPinnedFormula}
              aria-label="Bỏ ghim công thức"
            >
              <XIcon size={13} />
            </button>
          </div>
        )}

        <div className="url-row">
          <div className="url-input-shell">
            <LinkIcon size={16} style={{ color: 'var(--ink-secondary)', flexShrink: 0 }} />
            <label htmlFor="source-url-input" className="sr-only">
              Đường dẫn video TikTok mẫu
            </label>
            <input
              id="source-url-input"
              type="url"
              placeholder={pinnedFormula && productPhotos.length > 0 ? 'Có thể bỏ trống khi đã ghim công thức + ảnh SP' : 'Dán link video TikTok mẫu...'}
              value={sourceUrl}
              onChange={(e) => setSourceUrl(e.target.value)}
              autoComplete="off"
            />
          </div>

          <button
            type="button"
            className="btn-secondary"
            onClick={() => setSourceUrl(SAMPLE_TIKTOK_URL)}
          >
            Dán mẫu
          </button>

          <button
            type="button"
            className="btn-secondary"
            onClick={() => videoInputRef.current?.click()}
            aria-label="Tải file .mp4 dự phòng"
          >
            <UploadIcon size={14} />
            <span>Tải .mp4</span>
          </button>
          <input
            ref={videoInputRef}
            type="file"
            accept="video/mp4,video/quicktime,video/webm,video/x-m4v"
            className="sr-only"
            aria-label="Chọn file video nguồn"
            onChange={(e) => {
              const f = e.target.files?.[0] ?? null;
              setUploadedVideo(f);
              setLocalError(null);
              e.target.value = '';
            }}
          />

          <button type="submit" className="btn-primary" disabled={submitting}>
            <span>{submitting ? 'Đang khởi tạo...' : 'Tạo video ngay'}</span>
            <ArrowRightIcon size={14} />
          </button>
        </div>

        {uploadedVideo && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12 }}>
            <span className="pill pill-tint">Video gốc: {uploadedVideo.name}</span>
            <button
              type="button"
              className="btn-quiet"
              onClick={() => {
                setUploadedVideo(null);
                if (videoInputRef.current) videoInputRef.current.value = '';
              }}
              aria-label="Gỡ file video đã tải"
            >
              <XIcon size={12} />
              <span>Gỡ</span>
            </button>
          </div>
        )}

        <div className="composer-grid">
          <div>
            <label htmlFor="character-select" className="field-label">Nhân vật</label>
            <select
              id="character-select"
              className="select"
              value={characterSelection}
              onChange={(e) => setCharacterSelection(e.target.value)}
            >
              <option value="auto_pov">Tự động (Tay cầm / POV)</option>
              <option value="auto_synth">Tự sinh gương mặt AI mới</option>
              {characters.map((c) => (
                <option key={c.id} value={`saved:${c.id}`}>
                  {c.name}
                </option>
              ))}
            </select>
          </div>

          <div>
            <label htmlFor="custom-product-photos-input" className="field-label">
              Ảnh sản phẩm riêng (tùy chọn)
            </label>
            <input
              ref={photoInputRef}
              id="custom-product-photos-input"
              type="file"
              accept="image/png,image/jpeg,image/webp"
              multiple
              className="sr-only"
              aria-label="Tải ảnh sản phẩm"
              onChange={handlePhotoChange}
            />
            <button
              type="button"
              className="photo-upload-btn"
              onClick={() => photoInputRef.current?.click()}
            >
              <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {productPhotos.length > 0 ? `Đã chọn ${productPhotos.length}/4 ảnh` : 'Tự khóa từ video gốc'}
              </span>
              <span style={{ color: 'var(--tint)', fontSize: 12, fontWeight: 600 }}>Tải ảnh</span>
            </button>
          </div>

          <div>
            <label htmlFor="extra-note-input" className="field-label">Ghi chú bổ sung</label>
            <input
              id="extra-note-input"
              type="text"
              className="input"
              placeholder="VD: bàn gỗ nắng sớm, tông ấm..."
              value={extraNote}
              onChange={(e) => setExtraNote(e.target.value)}
            />
          </div>
        </div>

        {productPhotos.length > 0 && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            <div className="photo-strip">
              {photoPreviews.map((p, idx) => (
                <div key={`${p.name}-${idx}`} className="photo-thumb">
                  {p.url && <img src={p.url} alt={p.name} />}
                  <button
                    type="button"
                    className="photo-thumb-remove"
                    onClick={() => handleRemovePhoto(idx)}
                    aria-label={`Xóa ảnh ${p.name}`}
                  >
                    <XIcon size={10} />
                  </button>
                </div>
              ))}
              <div style={{ flex: 1, minWidth: 200 }}>
                <label htmlFor="custom-product-note" className="field-label">
                  Tên / Điểm nổi bật SP
                </label>
                <input
                  id="custom-product-note"
                  type="text"
                  className="input"
                  placeholder="VD: Serum Vitamin C 15% 30ml, chai nâu hổ phách"
                  value={productNote}
                  onChange={(e) => setProductNote(e.target.value)}
                />
              </div>
            </div>
          </div>
        )}

        {showReadinessHint && (
          <div
            className="banner banner-amber"
            role="status"
            style={{ justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap' }}
          >
            <span style={{ display: 'inline-flex', alignItems: 'flex-start', gap: 8 }}>
              <AlertIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
              <span>{missingIssues.join(' · ')}.</span>
            </span>
            <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
              {!missingFfmpeg && runMode === 'auto' && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: '4px 10px' }}
                  onClick={() => setRunMode('demo')}
                >
                  Dùng thử Demo nhanh
                </button>
              )}
              {onOpenConnections && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ fontSize: 11.5, padding: '4px 10px' }}
                  onClick={onOpenConnections}
                >
                  Mở Kết nối &amp; Tín dụng
                </button>
              )}
            </span>
          </div>
        )}

        {displayError && (
          <div className="banner banner-red" role="alert">
            <AlertIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
            <span>{displayError}</span>
          </div>
        )}

        <div className="composer-footer">
          <label className="checkbox-row">
            <input
              type="checkbox"
              checked={pauseAtStep3}
              onChange={(e) => setPauseAtStep3(e.target.checked)}
            />
            <span>Dừng xem lại ở Bước 3 (Storyboard)</span>
          </label>
          <span className="mono" style={{ fontSize: 11.5 }}>
            nano3 · omni-1.2 / veo-lite · native audio
          </span>
        </div>
      </form>
    </section>
  );
}
