import type {
  AppSettings,
  CharacterProfile,
  CreateRunPayload,
  ExportResponse,
  PreflightResult,
  QaFixRule,
  RegenerateShotPayload,
  RunDetail,
  RunEvent,
  RunSummary,
  TrendFormula,
} from '../types';

const JSON_HEADERS = { 'Content-Type': 'application/json' };

interface VideoLabWindowGlobals {
  __VIDEOLAB_API_BASE__?: string;
  __TAURI__?: {
    core?: {
      invoke: <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;
    };
  };
}

export function resolveApiUrl(url: string): string {
  if (!url) return url;
  if (/^https?:\/\//i.test(url) || url.startsWith('blob:') || url.startsWith('data:')) {
    return url;
  }
  const base =
    typeof window !== 'undefined'
      ? (window as unknown as VideoLabWindowGlobals).__VIDEOLAB_API_BASE__
      : undefined;
  if (!base) return url;
  const trimmed = base.replace(/\/+$/, '');
  return url.startsWith('/') ? `${trimmed}${url}` : `${trimmed}/${url}`;
}

export function normalizeVoicePreset(voiceId?: string | null): string {
  const v = (voiceId ?? '').trim();
  if (!v || v === 'vi-VN-HoaiMyNeural') return 'vi_female_natural';
  if (v === 'vi-VN-NamMinhNeural') return 'vi_male_natural';
  return v;
}

export function isNativeDesktop(): boolean {
  return (
    typeof window !== 'undefined' &&
    Boolean((window as unknown as VideoLabWindowGlobals).__TAURI__?.core?.invoke)
  );
}

export async function saveExportedFileNative(
  runId: string,
  kind: 'mp4' | 'zip',
  defaultFilename: string,
  allowWarning = false,
): Promise<string | null> {
  const invoke =
    typeof window !== 'undefined'
      ? (window as unknown as VideoLabWindowGlobals).__TAURI__?.core?.invoke
      : undefined;
  if (!invoke) return null;
  return invoke<string | null>('save_exported_file', {
    runId,
    kind,
    defaultFilename,
    allowWarning,
  });
}

async function extractErrorMessage(res: Response): Promise<string> {
  try {
    const data = (await res.json()) as { detail?: unknown };
    if (typeof data.detail === 'string' && data.detail.trim()) {
      return data.detail;
    }
    if (Array.isArray(data.detail) && data.detail.length > 0) {
      const first = data.detail[0] as { msg?: string };
      if (first?.msg) return first.msg;
    }
  } catch {
    // Non-JSON error body
  }
  return `Lỗi máy chủ (${res.status}).`;
}

async function requestJson<T>(url: string, init?: RequestInit): Promise<T> {
  const res = await fetch(resolveApiUrl(url), init);
  if (!res.ok) {
    throw new Error(await extractErrorMessage(res));
  }
  return (await res.json()) as T;
}

export function getPreflight(profile?: string, refresh = false): Promise<PreflightResult> {
  const sp = new URLSearchParams();
  if (profile) sp.set('profile', profile);
  if (refresh) sp.set('refresh', 'true');
  const qs = sp.toString();
  return requestJson<PreflightResult>(`/api/preflight${qs ? `?${qs}` : ''}`);
}

export function installMissingTools(): Promise<PreflightResult> {
  return requestJson<PreflightResult>('/api/preflight/install-tools', {
    method: 'POST',
  });
}

export function installAsrModels(languages: string[]): Promise<PreflightResult> {
  return requestJson<PreflightResult>('/api/preflight/install-asr-models', {
    method: 'POST',
    headers: JSON_HEADERS,
    body: JSON.stringify({ languages }),
  });
}

export function launchGflowLogin(
  profile?: string,
): Promise<{ launched: boolean; profile: string; message: string }> {
  return requestJson<{ launched: boolean; profile: string; message: string }>(
    '/api/preflight/gflow-login',
    {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(profile ? { profile } : {}),
    },
  );
}

export function getSettings(): Promise<AppSettings> {
  return requestJson<AppSettings>('/api/settings');
}

export function updateSettings(patch: Partial<AppSettings>): Promise<AppSettings> {
  return requestJson<AppSettings>('/api/settings', {
    method: 'PUT',
    headers: JSON_HEADERS,
    body: JSON.stringify(patch),
  });
}

export function listCharacters(): Promise<CharacterProfile[]> {
  return requestJson<CharacterProfile[]>('/api/characters');
}

export function createCharacter(formData: FormData): Promise<CharacterProfile> {
  return requestJson<CharacterProfile>('/api/characters', {
    method: 'POST',
    body: formData,
  });
}

export function deleteCharacter(characterId: string): Promise<{ deleted: boolean; id: string }> {
  return requestJson<{ deleted: boolean; id: string }>(
    `/api/characters/${encodeURIComponent(characterId)}`,
    { method: 'DELETE' },
  );
}

export function listFormulas(params?: { q?: string; category?: string }): Promise<TrendFormula[]> {
  const sp = new URLSearchParams();
  if (params?.q?.trim()) sp.set('q', params.q.trim());
  if (params?.category && params.category !== 'Tất cả') sp.set('category', params.category);
  const qs = sp.toString();
  return requestJson<TrendFormula[]>(`/api/library/formulas${qs ? `?${qs}` : ''}`);
}

export function listQaRules(category?: string): Promise<QaFixRule[]> {
  const sp = new URLSearchParams();
  if (category && category !== 'Tất cả') sp.set('category', category);
  const qs = sp.toString();
  return requestJson<QaFixRule[]>(`/api/library/qa-rules${qs ? `?${qs}` : ''}`);
}

export function toggleQaRule(ruleId: string, enabled: boolean): Promise<QaFixRule> {
  return requestJson<QaFixRule>(`/api/library/qa-rules/${encodeURIComponent(ruleId)}`, {
    method: 'PATCH',
    headers: JSON_HEADERS,
    body: JSON.stringify({ enabled }),
  });
}

export function listRecentRuns(limit = 10): Promise<RunSummary[]> {
  return requestJson<RunSummary[]>(`/api/runs?limit=${limit}`);
}

export function getRun(runId: string): Promise<RunDetail> {
  return requestJson<RunDetail>(`/api/runs/${encodeURIComponent(runId)}`);
}

export function createRun(payload: CreateRunPayload): Promise<RunDetail> {
  const hasFiles = Boolean(payload.uploaded_video) || payload.custom_product_photos.length > 0;

  if (hasFiles) {
    const fd = new FormData();
    if (payload.source_url.trim()) fd.append('source_url', payload.source_url.trim());
    if (payload.uploaded_video) fd.append('uploaded_video', payload.uploaded_video);
    for (const photo of payload.custom_product_photos) {
      fd.append('custom_product_photos', photo);
    }
    if (payload.custom_product_note.trim()) {
      fd.append('custom_product_note', payload.custom_product_note.trim());
    }
    fd.append('character_mode', payload.character_mode);
    if (payload.character_mode === 'saved' && payload.character_id) {
      fd.append('character_id', payload.character_id);
    }
    if (payload.extra_note.trim()) fd.append('extra_note', payload.extra_note.trim());
    if (payload.pinned_formula_id) fd.append('pinned_formula_id', payload.pinned_formula_id);
    fd.append('pause_at_step3', String(payload.pause_at_step3));
    if (payload.video_model) fd.append('video_model', payload.video_model);
    if (payload.profile_name) fd.append('profile_name', payload.profile_name);
    fd.append('run_mode', payload.run_mode);

    return requestJson<RunDetail>('/api/runs', {
      method: 'POST',
      body: fd,
    });
  }

  return requestJson<RunDetail>('/api/runs', {
    method: 'POST',
    headers: JSON_HEADERS,
    body: JSON.stringify({
      source_url: payload.source_url.trim(),
      pinned_formula_id: payload.pinned_formula_id,
      character_mode: payload.character_mode,
      character_id: payload.character_mode === 'saved' ? payload.character_id : null,
      custom_product_photos: [],
      custom_product_note: payload.custom_product_note.trim(),
      extra_note: payload.extra_note.trim(),
      pause_at_step3: payload.pause_at_step3,
      video_model: payload.video_model ?? null,
      profile_name: payload.profile_name ?? null,
      run_mode: payload.run_mode,
    }),
  });
}

export function continueRun(runId: string): Promise<RunDetail> {
  return requestJson<RunDetail>(`/api/runs/${encodeURIComponent(runId)}/continue`, {
    method: 'POST',
  });
}

export function resumeRun(runId: string): Promise<RunDetail> {
  return requestJson<RunDetail>(`/api/runs/${encodeURIComponent(runId)}/resume`, {
    method: 'POST',
  });
}

export function regenerateShot(
  runId: string,
  shotIndex: number,
  body: RegenerateShotPayload,
): Promise<RunDetail> {
  return requestJson<RunDetail>(
    `/api/runs/${encodeURIComponent(runId)}/shots/${shotIndex}/regenerate`,
    {
      method: 'POST',
      headers: JSON_HEADERS,
      body: JSON.stringify(body),
    },
  );
}

export function exportRun(runId: string, allowWarning = false): Promise<ExportResponse> {
  return requestJson<ExportResponse>(`/api/runs/${encodeURIComponent(runId)}/export`, {
    method: 'POST',
    headers: JSON_HEADERS,
    body: JSON.stringify({ allow_warning: allowWarning }),
  });
}

const KNOWN_SSE_EVENTS = [
  'run_started',
  'progress',
  'ingested',
  'lessons_ready',
  'learner_warning',
  'product_lock_ready',
  'script_ready',
  'step_changed',
  'shot_qa_retry',
  'qa_rule_learned',
  'shot_qa_failed',
  'shot_updated',
  'needs_frame_fix',
  'paused_step3',
  'assembled',
  'qa2_retry',
  'run_completed',
  'error',
  'snapshot',
] as const;

const TERMINAL_EVENT_STATUSES = new Set([
  'completed',
  'completed_with_warnings',
  'policy_blocked',
  'paused_step3',
  'needs_frame_fix',
  'failed',
  'cancelled',
]);

export function subscribeRunEvents(
  runId: string,
  onEvent: (event: RunEvent) => void,
  onPollFallback: () => void,
): () => void {
  let closed = false;
  let pollTimer: number | null = null;
  let es: EventSource | null = null;

  const stopPolling = () => {
    if (pollTimer !== null) {
      window.clearInterval(pollTimer);
      pollTimer = null;
    }
  };

  const startPolling = () => {
    if (closed || pollTimer !== null) return;
    pollTimer = window.setInterval(() => {
      if (!closed) onPollFallback();
    }, 1800);
  };

  if (typeof EventSource !== 'undefined') {
    es = new EventSource(resolveApiUrl(`/api/runs/${encodeURIComponent(runId)}/events`));
    const handleMessage = (ev: MessageEvent) => {
      if (closed) return;
      try {
        const parsed = JSON.parse(ev.data) as RunEvent;
        onEvent(parsed);
        if (parsed.status && TERMINAL_EVENT_STATUSES.has(parsed.status)) {
          stopPolling();
          es?.close();
        }
      } catch {
        // Ignore malformed SSE event payloads
      }
    };
    for (const eventName of KNOWN_SSE_EVENTS) {
      es.addEventListener(eventName, handleMessage as EventListener);
    }
    es.onopen = () => {
      stopPolling();
    };
    es.onmessage = handleMessage;
    es.onerror = () => {
      if (!closed) {
        startPolling();
      }
    };
  } else {
    startPolling();
  }

  return () => {
    closed = true;
    stopPolling();
    es?.close();
  };
}

export function withCacheBust(url: string, version?: string | null): string {
  const resolved = resolveApiUrl(url);
  if (!version) return resolved;
  const sep = resolved.includes('?') ? '&' : '?';
  return `${resolved}${sep}v=${encodeURIComponent(version)}`;
}

export function buildDownloadUrl(baseUrl: string, allowWarning = false, asAttachment = true): string {
  const resolved = resolveApiUrl(baseUrl);
  const sp = new URLSearchParams();
  if (asAttachment) sp.set('download', '1');
  if (allowWarning) sp.set('allow_warning', 'true');
  const qs = sp.toString();
  return qs ? `${resolved}${resolved.includes('?') ? '&' : '?'}${qs}` : resolved;
}
