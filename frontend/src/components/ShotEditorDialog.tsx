import { useEffect, useId, useRef, useState } from 'react';
import type { RegenerateShotPayload, ShotSpec } from '../types';
import { AlertIcon, RefreshIcon, XIcon } from './Icons';

interface ShotEditorDialogProps {
  shot: ShotSpec | null;
  busy: boolean;
  onClose: () => void;
  onRegenerate: (shotIndex: number, payload: RegenerateShotPayload) => Promise<void>;
}

export function ShotEditorDialog({
  shot,
  busy,
  onClose,
  onRegenerate,
}: ShotEditorDialogProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const onCloseRef = useRef(onClose);
  const currentShotKeyRef = useRef<string | null>(null);
  const titleId = useId();
  const [scriptVi, setScriptVi] = useState('');
  const [backgroundVi, setBackgroundVi] = useState('');
  const [imagePromptEn, setImagePromptEn] = useState('');
  const [durationSec, setDurationSec] = useState('4.5');
  const [localError, setLocalError] = useState<string | null>(null);

  useEffect(() => {
    onCloseRef.current = onClose;
  }, [onClose]);

  const shotKey = shot ? `${shot.run_id}:${shot.id ?? shot.shot_index}` : null;
  currentShotKeyRef.current = shotKey;

  useEffect(() => {
    if (shot) {
      setScriptVi(shot.script_vi || '');
      setBackgroundVi(shot.background_vi || '');
      setImagePromptEn(shot.image_prompt_en || '');
      setDurationSec(String(shot.duration_sec || 4));
      setLocalError(null);
    }
  }, [shot]);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;

    if (shot) {
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [shot]);

  // Reset returnValue and synchronize close state with native Esc / closedby="any"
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

  const handleSubmit = async (ev: React.FormEvent) => {
    ev.preventDefault();
    if (!shot) return;
    setLocalError(null);

    const parsedDuration = Number(durationSec);
    if (!Number.isFinite(parsedDuration) || parsedDuration < 1 || parsedDuration > 15) {
      setLocalError('Thời lượng cảnh nên từ 1 đến 15 giây.');
      return;
    }

    const submittedKey = `${shot.run_id}:${shot.id ?? shot.shot_index}`;
    const trimmedPrompt = imagePromptEn.trim();
    const initialPrompt = (shot.image_prompt_en || '').trim();
    const bgChanged = backgroundVi.trim() !== (shot.background_vi || '').trim();
    const payload: RegenerateShotPayload = {
      script_vi: scriptVi.trim(),
      background_vi: backgroundVi.trim(),
      duration_sec: parsedDuration,
    };
    if (trimmedPrompt !== initialPrompt || (!bgChanged && trimmedPrompt)) {
      payload.image_prompt_en = trimmedPrompt;
    }
    try {
      await onRegenerate(shot.shot_index, payload);
      if (currentShotKeyRef.current === submittedKey && dialogRef.current?.open) {
        dialogRef.current.close();
      }
    } catch (err) {
      if (currentShotKeyRef.current === submittedKey) {
        setLocalError(err instanceof Error ? err.message : 'Không thể tạo lại cảnh.');
      }
    }
  };

  const humanIndex = shot ? shot.shot_index + 1 : 1;
  const qa = shot?.qa1_result;

  return (
    <dialog
      ref={dialogRef}
      className="shot-dialog"
      aria-labelledby={titleId}
      {...({ closedby: 'any' } as Record<string, string>)}
    >
      {shot && (
        <form onSubmit={handleSubmit}>
          <div className="dialog-head">
            <div>
              <h1 id={titleId}>Chỉnh sửa Cảnh {humanIndex}</h1>
              <div style={{ fontSize: 12, color: 'var(--ink-secondary)' }}>
                Cập nhật và render lại đúng cảnh này (không tốn lại credit các cảnh đạt chuẩn).
              </div>
            </div>
            <button
              type="button"
              className="icon-btn"
              onClick={() => dialogRef.current?.close()}
              aria-label="Đóng cửa sổ chỉnh sửa"
            >
              <XIcon size={15} />
            </button>
          </div>

          <div className="dialog-body">
            {qa && (!qa.passed || shot.qa1_retries > 0) && (
              <div className={`banner ${qa.passed ? 'banner-amber' : 'banner-red'}`}>
                <AlertIcon size={15} style={{ flexShrink: 0, marginTop: 1 }} />
                <div>
                  <div>
                    <strong>{qa.passed ? `Đã tự sửa lần ${shot.qa1_retries}/2` : 'Chưa đạt QA Chặng 1'}</strong>
                    {qa.notes_vi ? ` — ${qa.notes_vi}` : ''}
                  </div>
                  {qa.patch_instruction && (
                    <div className="mono" style={{ fontSize: 11, marginTop: 3 }}>
                      Gợi ý vá: {qa.patch_instruction}
                    </div>
                  )}
                </div>
              </div>
            )}

            <div>
              <label htmlFor="shot-edit-script" className="field-label">
                Lời thoại / Phụ đề tiếng Việt
              </label>
              <textarea
                id="shot-edit-script"
                className="textarea"
                rows={3}
                autoFocus
                value={scriptVi}
                onChange={(e) => setScriptVi(e.target.value)}
              />
            </div>

            <div style={{ display: 'grid', gridTemplateColumns: '1fr 120px', gap: 10 }}>
              <div>
                <label htmlFor="shot-edit-bg" className="field-label">
                  Bối cảnh mới
                </label>
                <input
                  id="shot-edit-bg"
                  type="text"
                  className="input"
                  value={backgroundVi}
                  onChange={(e) => setBackgroundVi(e.target.value)}
                />
              </div>
              <div>
                <label htmlFor="shot-edit-duration" className="field-label">
                  Thời lượng (giây)
                </label>
                <input
                  id="shot-edit-duration"
                  type="number"
                  step="0.5"
                  min="1"
                  max="15"
                  className="input tabular-nums"
                  value={durationSec}
                  onChange={(e) => setDurationSec(e.target.value)}
                />
              </div>
            </div>

            <details className="prompt-details">
              <summary>Prompt ảnh tiếng Anh (Nano Banana 3 — nâng cao)</summary>
              <label htmlFor="shot-edit-prompt" className="sr-only">
                Prompt ảnh tiếng Anh
              </label>
              <textarea
                id="shot-edit-prompt"
                className="textarea"
                rows={5}
                value={imagePromptEn}
                onChange={(e) => setImagePromptEn(e.target.value)}
              />
            </details>

            {localError && (
              <div className="banner banner-red" role="alert">
                <span>{localError}</span>
              </div>
            )}
          </div>

          <div className="dialog-foot">
            <button
              type="button"
              className="btn-secondary"
              onClick={() => dialogRef.current?.close()}
            >
              Hủy
            </button>
            <button type="submit" className="btn-primary" disabled={busy}>
              <RefreshIcon size={14} />
              <span>{busy ? 'Đang tạo lại...' : 'Tạo lại cảnh này'}</span>
            </button>
          </div>
        </form>
      )}
    </dialog>
  );
}
