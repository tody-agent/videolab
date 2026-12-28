import { useRef, useState } from 'react';
import { createCharacter, deleteCharacter, normalizeVoicePreset, resolveApiUrl } from '../api/client';
import type { CharacterProfile } from '../types';
import { PlusIcon, TrashIcon, UploadIcon } from './Icons';

interface CharactersViewProps {
  characters: CharacterProfile[];
  onRefresh: () => Promise<void>;
}

export function CharactersView({ characters, onRefresh }: CharactersViewProps) {
  const [name, setName] = useState('');
  const [voiceId, setVoiceId] = useState('vi_female_natural');
  const [notes, setNotes] = useState('');
  const [faceFile, setFaceFile] = useState<File | null>(null);
  const [bodyFile, setBodyFile] = useState<File | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const faceRef = useRef<HTMLInputElement | null>(null);
  const bodyRef = useRef<HTMLInputElement | null>(null);

  const handleCreate = async (ev: React.FormEvent) => {
    ev.preventDefault();
    setError(null);
    if (!name.trim()) {
      setError('Vui lòng nhập tên nhân vật.');
      return;
    }
    if (!faceFile) {
      setError('Cần tải lên ảnh chân dung (face).');
      return;
    }
    const fd = new FormData();
    fd.append('name', name.trim());
    fd.append('voice_id', voiceId);
    fd.append('notes', notes.trim());
    fd.append('face_file', faceFile);
    if (bodyFile) fd.append('body_file', bodyFile);

    setSaving(true);
    try {
      await createCharacter(fd);
      setName('');
      setNotes('');
      setFaceFile(null);
      setBodyFile(null);
      if (faceRef.current) faceRef.current.value = '';
      if (bodyRef.current) bodyRef.current.value = '';
      await onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Không thể lưu nhân vật.');
    } finally {
      setSaving(false);
    }
  };

  const handleDelete = async (char: CharacterProfile) => {
    setError(null);
    try {
      await deleteCharacter(char.id);
      await onRefresh();
    } catch (err) {
      setError(err instanceof Error ? err.message : 'Không thể xóa nhân vật.');
    }
  };

  return (
    <section className="view-split" aria-label="Kho nhân vật cục bộ">
      <div className="view-panel">
        <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
          <div>
            <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>Danh sách nhân vật</h2>
            <p style={{ margin: '2px 0 0', fontSize: 12, color: 'var(--ink-secondary)' }}>
              Truyền trực tiếp file ảnh cục bộ qua <code className="mono">--ref</code> để ổn định trên cả flow.google.com và labs.google.
            </p>
          </div>
          <span className="pill pill-neutral tabular-nums">{characters.length} nhân vật</span>
        </div>

        <div className="scroll-region" style={{ flex: 1, minHeight: 0 }}>
          <div className="char-grid">
            {characters.map((char) => (
              <div key={char.id} className="char-card">
                <div className="char-head">
                  {char.face_url ? (
                    <img src={resolveApiUrl(char.face_url)} alt={char.name} className="char-avatar" />
                  ) : (
                    <div className="char-avatar-fallback" aria-hidden="true">
                      {char.name.slice(0, 1).toUpperCase()}
                    </div>
                  )}
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ fontSize: 13.5, fontWeight: 600, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis' }}>
                      {char.name}
                    </div>
                    <div className="mono" style={{ fontSize: 10.5, color: 'var(--ink-secondary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {normalizeVoicePreset(char.voice_id)}
                    </div>
                  </div>
                </div>
                <p style={{ margin: 0, fontSize: 12, color: 'var(--ink-secondary)', lineHeight: 1.38, minHeight: 34 }}>
                  {char.notes || 'Chưa có ghi chú phong cách.'}
                </p>
                <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
                  <span className="pill pill-neutral">{char.body_url ? 'Face + Body' : 'Face PNG'}</span>
                  <button
                    type="button"
                    className="btn-danger"
                    onClick={() => handleDelete(char)}
                    aria-label={`Xóa nhân vật ${char.name}`}
                  >
                    <TrashIcon size={12} />
                    <span>Xóa</span>
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>

      <form className="view-panel" onSubmit={handleCreate}>
        <h2 style={{ margin: 0, fontSize: 15, fontWeight: 600 }}>Thêm nhân vật mới</h2>

        <div>
          <label htmlFor="char-name" className="field-label">Tên nhân vật</label>
          <input
            id="char-name"
            type="text"
            className="input"
            placeholder="VD: Minh Anh"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div>
          <label htmlFor="char-voice" className="field-label">Phong cách giọng gốc trong video</label>
          <select
            id="char-voice"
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
          <label htmlFor="char-notes" className="field-label">Ghi chú phong cách</label>
          <textarea
            id="char-notes"
            className="textarea"
            rows={2}
            placeholder="Ánh sáng dịu, review tự nhiên..."
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
          />
        </div>

        <div>
          <label htmlFor="char-face-file" className="field-label">Ảnh chân dung (bắt buộc)</label>
          <input
            id="char-face-file"
            ref={faceRef}
            type="file"
            accept="image/png,image/jpeg,image/webp"
            className="sr-only"
            aria-label="Ảnh chân dung (bắt buộc)"
            onChange={(e) => setFaceFile(e.target.files?.[0] ?? null)}
          />
          <button type="button" className="photo-upload-btn" onClick={() => faceRef.current?.click()}>
            <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {faceFile ? faceFile.name : 'Chọn ảnh face.png...'}
            </span>
            <UploadIcon size={14} />
          </button>
        </div>

        <div>
          <label htmlFor="char-body-file" className="field-label">Ảnh toàn thân (tùy chọn)</label>
          <input
            id="char-body-file"
            ref={bodyRef}
            type="file"
            accept="image/png,image/jpeg,image/webp"
            className="sr-only"
            aria-label="Ảnh toàn thân (tùy chọn)"
            onChange={(e) => setBodyFile(e.target.files?.[0] ?? null)}
          />
          <button type="button" className="photo-upload-btn" onClick={() => bodyRef.current?.click()}>
            <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {bodyFile ? bodyFile.name : 'Chọn ảnh body.png...'}
            </span>
            <UploadIcon size={14} />
          </button>
        </div>

        {error && (
          <div className="banner banner-red" role="alert">
            <span>{error}</span>
          </div>
        )}

        <button type="submit" className="btn-primary" style={{ marginTop: 'auto' }} disabled={saving}>
          <PlusIcon size={14} />
          <span>{saving ? 'Đang lưu...' : 'Lưu nhân vật'}</span>
        </button>
      </form>
    </section>
  );
}
