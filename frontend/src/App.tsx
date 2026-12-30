import { useCallback, useEffect, useRef, useState } from 'react';
import {
  buildDownloadUrl,
  continueRun,
  createRun,
  exportRun,
  getPreflight,
  getRun,
  getSettings,
  isNativeDesktop,
  listCharacters,
  listFormulas,
  listQaRules,
  listRecentRuns,
  regenerateShot,
  resumeRun,
  saveExportedFileNative,
  subscribeRunEvents,
} from './api/client';
import { CharactersView } from './components/CharactersView';
import { ConnectionsView } from './components/ConnectionsView';
import { Sidebar } from './components/Sidebar';
import { ShotEditorDialog } from './components/ShotEditorDialog';
import { Step1Input } from './components/Step1Input';
import { Step2Learn } from './components/Step2Learn';
import { Step3Storyboard } from './components/Step3Storyboard';
import { Step4AuditExport } from './components/Step4AuditExport';
import { TopStepperBar } from './components/TopStepperBar';
import { TrendLibraryView } from './components/TrendLibraryView';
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
  ShotSpec,
  SidebarView,
  StudioStep,
  TrendFormula,
} from './types';

const THEME_STORAGE_KEY = 'videolab-theme';

function getSystemTheme(): 'light' | 'dark' {
  if (typeof window === 'undefined' || !window.matchMedia) return 'light';
  return window.matchMedia('(prefers-color-scheme: dark)')?.matches ? 'dark' : 'light';
}

function getStoredTheme(): 'light' | 'dark' | null {
  try {
    const val = window.localStorage.getItem(THEME_STORAGE_KEY);
    return val === 'light' || val === 'dark' ? val : null;
  } catch {
    return null;
  }
}

function applyThemePreference(pref: 'light' | 'dark' | null): void {
  const meta = document.querySelector('meta[name="color-scheme"]');
  if (pref === 'light' || pref === 'dark') {
    meta?.setAttribute('content', pref);
    document.documentElement.dataset.theme = pref;
  } else {
    meta?.setAttribute('content', 'light dark');
    delete document.documentElement.dataset.theme;
  }
}

function clampStep(step: number): StudioStep {
  if (step <= 1) return 1;
  if (step === 2) return 2;
  if (step === 3) return 3;
  return 4;
}

export default function App() {
  const [themeOverride, setThemeOverride] = useState<'light' | 'dark' | null>(() => getStoredTheme());
  const [systemTheme, setSystemTheme] = useState<'light' | 'dark'>(() => getSystemTheme());
  const renderedTheme: 'light' | 'dark' = themeOverride ?? systemTheme;

  const [activeView, setActiveView] = useState<SidebarView>('studio');
  const [activeStep, setActiveStep] = useState<StudioStep>(1);

  const [characters, setCharacters] = useState<CharacterProfile[]>([]);
  const [formulas, setFormulas] = useState<TrendFormula[]>([]);
  const [qaRules, setQaRules] = useState<QaFixRule[]>([]);
  const [recentRuns, setRecentRuns] = useState<RunSummary[]>([]);
  const [preflight, setPreflight] = useState<PreflightResult | null>(null);
  const [settings, setSettings] = useState<AppSettings | null>(null);

  const [pinnedFormula, setPinnedFormula] = useState<TrendFormula | null>(null);
  const [activeRun, setActiveRun] = useState<RunDetail | null>(null);
  const [editingShot, setEditingShot] = useState<ShotSpec | null>(null);
  const [exportResult, setExportResult] = useState<ExportResponse | null>(null);

  const [submittingRun, setSubmittingRun] = useState(false);
  const [runError, setRunError] = useState<string | null>(null);
  const [continuingRun, setContinuingRun] = useState(false);
  const [regeneratingShot, setRegeneratingShot] = useState(false);
  const [exportingRun, setExportingRun] = useState(false);
  const [refreshingPreflight, setRefreshingPreflight] = useState(false);

  const refreshDebounceRef = useRef<number | null>(null);
  const selectedRunIdRef = useRef<string | null>(null);
  const fetchSeqRef = useRef(0);
  const switchSeqRef = useRef(0);
  const connectionsProbedRef = useRef(false);

  // Sync theme preference changes
  useEffect(() => {
    applyThemePreference(themeOverride);
  }, [themeOverride]);

  useEffect(() => {
    if (!window.matchMedia) return;
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const onChange = (ev: MediaQueryListEvent) => setSystemTheme(ev.matches ? 'dark' : 'light');
    mq.addEventListener?.('change', onChange);
    const onStorage = (ev: StorageEvent) => {
      if (ev.key === THEME_STORAGE_KEY) {
        setThemeOverride(ev.newValue === 'light' || ev.newValue === 'dark' ? ev.newValue : null);
      }
    };
    window.addEventListener('storage', onStorage);
    return () => {
      mq.removeEventListener?.('change', onChange);
      window.removeEventListener('storage', onStorage);
    };
  }, []);

  const handleToggleTheme = () => {
    const target: 'light' | 'dark' = renderedTheme === 'dark' ? 'light' : 'dark';
    const nextOverride = target === systemTheme ? null : target;
    setThemeOverride(nextOverride);
    try {
      if (nextOverride) {
        window.localStorage.setItem(THEME_STORAGE_KEY, nextOverride);
      } else {
        window.localStorage.removeItem(THEME_STORAGE_KEY);
      }
    } catch {
      // Storage unavailable
    }
  };

  const refreshCharacters = useCallback(async () => {
    try {
      setCharacters(await listCharacters());
    } catch {
      // Keep previous list on transient error
    }
  }, []);

  const refreshFormulas = useCallback(async () => {
    try {
      setFormulas(await listFormulas());
    } catch {
      // Ignore transient error
    }
  }, []);

  const refreshRules = useCallback(async () => {
    try {
      setQaRules(await listQaRules());
    } catch {
      // Ignore transient error
    }
  }, []);

  const refreshRecentRuns = useCallback(async () => {
    try {
      setRecentRuns(await listRecentRuns(10));
    } catch {
      // Ignore transient error
    }
  }, []);

  const refreshPreflight = useCallback(async () => {
    setRefreshingPreflight(true);
    try {
      const pf = await getPreflight(undefined, true);
      setPreflight(pf);
      if (pf.settings) setSettings(pf.settings);
    } catch {
      // Keep last known status
    } finally {
      setRefreshingPreflight(false);
    }
  }, []);

  useEffect(() => {
    if (activeView === 'connections' && !connectionsProbedRef.current) {
      connectionsProbedRef.current = true;
      void refreshPreflight();
    }
  }, [activeView, refreshPreflight]);

  // Two-phase bootstrap load: critical Step-1 inputs first, secondary lists after first paint
  useEffect(() => {
    void Promise.allSettled([
      refreshCharacters(),
      getSettings().then(setSettings).catch(() => undefined),
      getPreflight(undefined, false).then((pf) => {
        setPreflight(pf);
        if (pf.settings) setSettings(pf.settings);
      }).catch(() => undefined),
    ]);
    const deferredTimer = window.setTimeout(() => {
      void Promise.allSettled([
        refreshFormulas(),
        refreshRules(),
        refreshRecentRuns(),
      ]);
    }, 16);
    return () => {
      window.clearTimeout(deferredTimer);
    };
  }, [refreshCharacters, refreshFormulas, refreshRules, refreshRecentRuns]);

  const fetchRunDetail = useCallback(async (runId: string, autoAdvance = false) => {
    const seq = ++fetchSeqRef.current;
    try {
      const detail = await getRun(runId);
      if (selectedRunIdRef.current !== runId || fetchSeqRef.current !== seq) return;
      setActiveRun(detail);
      if (autoAdvance) {
        setActiveStep(clampStep(detail.step));
      }
    } catch {
      // Ignore transient error during polling
    }
  }, []);

  // Subscribe to SSE while activeRun is running/queued
  const runId = activeRun?.id ?? null;
  useEffect(() => {
    setContinuingRun(false);
    setRegeneratingShot(false);
    setExportingRun(false);
  }, [runId]);
  const runIsLive = Boolean(
    activeRun && (activeRun.active || activeRun.status === 'queued' || activeRun.status === 'running'),
  );

  useEffect(() => {
    if (!runId || !runIsLive) return;

    const scheduleDetailRefresh = (autoAdvance: boolean) => {
      if (refreshDebounceRef.current !== null) {
        window.clearTimeout(refreshDebounceRef.current);
      }
      refreshDebounceRef.current = window.setTimeout(() => {
        refreshDebounceRef.current = null;
        void fetchRunDetail(runId, autoAdvance);
      }, 120);
    };

    const unsubscribe = subscribeRunEvents(
      runId,
      (ev: RunEvent) => {
        if (selectedRunIdRef.current !== ev.run_id) return;
        setActiveRun((prev) => {
          if (!prev || prev.id !== ev.run_id) return prev;
          return {
            ...prev,
            progress_message: ev.message || prev.progress_message,
            status: ev.status ?? prev.status,
            step: ev.step ?? prev.step,
            active:
              ev.status === 'completed' ||
              ev.status === 'completed_with_warnings' ||
              ev.status === 'policy_blocked' ||
              ev.status === 'failed' ||
              ev.status === 'cancelled' ||
              ev.status === 'paused_step3' ||
              ev.status === 'needs_frame_fix'
                ? false
                : prev.active,
          };
        });

        const advanceEvents = new Set([
          'step_changed',
          'paused_step3',
          'needs_frame_fix',
          'assembled',
          'run_completed',
        ]);
        const detailEvents = new Set([
          'ingested',
          'source_forensics_ready',
          'lessons_ready',
          'product_lock_ready',
          'script_ready',
          'shot_qa_retry',
          'shot_qa_failed',
          'shot_updated',
          'output_forensics_ready',
          'error',
          'snapshot',
          ...advanceEvents,
        ]);

        if (detailEvents.has(ev.type)) {
          scheduleDetailRefresh(advanceEvents.has(ev.type));
        }
        if (ev.type === 'lessons_ready' || ev.type === 'run_completed') {
          void refreshFormulas();
          void refreshRecentRuns();
        }
        if (ev.type === 'qa_rule_learned') {
          void refreshRules();
        }
      },
      () => {
        void fetchRunDetail(runId, false);
      },
    );

    return () => {
      unsubscribe();
      if (refreshDebounceRef.current !== null) {
        window.clearTimeout(refreshDebounceRef.current);
        refreshDebounceRef.current = null;
      }
    };
  }, [runId, runIsLive, fetchRunDetail, refreshFormulas, refreshRules, refreshRecentRuns]);

  const handleCreateRun = async (payload: CreateRunPayload) => {
    const seq = ++switchSeqRef.current;
    fetchSeqRef.current += 1;
    setEditingShot(null);
    setSubmittingRun(true);
    setRunError(null);
    setExportResult(null);
    try {
      const created = await createRun({
        ...payload,
        video_model: settings?.default_video_model,
        profile_name: settings?.default_profile,
      });
      if (switchSeqRef.current !== seq) return;
      selectedRunIdRef.current = created.id;
      setActiveRun(created);
      setActiveView('studio');
      setActiveStep(2);
      void refreshRecentRuns();
    } catch (err) {
      if (switchSeqRef.current === seq) {
        setRunError(err instanceof Error ? err.message : 'Không thể tạo lượt chạy mới.');
      }
    } finally {
      if (switchSeqRef.current === seq) {
        setSubmittingRun(false);
      }
    }
  };

  const handleOpenRecentRun = async (summary: RunSummary) => {
    const seq = ++switchSeqRef.current;
    fetchSeqRef.current += 1;
    setEditingShot(null);
    setExportResult(null);
    setRunError(null);
    setActiveView('studio');
    try {
      const detail = await getRun(summary.id);
      if (switchSeqRef.current !== seq) return;
      selectedRunIdRef.current = detail.id;
      setActiveRun(detail);
      setActiveStep(clampStep(detail.step));
    } catch (err) {
      if (switchSeqRef.current === seq) {
        setRunError(err instanceof Error ? err.message : 'Không mở được lượt chạy.');
      }
    }
  };

  const handleResumeRun = async (id: string) => {
    const seq = ++switchSeqRef.current;
    fetchSeqRef.current += 1;
    setEditingShot(null);
    setExportResult(null);
    setRunError(null);
    setActiveView('studio');
    try {
      const detail = await resumeRun(id);
      if (switchSeqRef.current !== seq) return;
      selectedRunIdRef.current = detail.id;
      setActiveRun(detail);
      setActiveStep(clampStep(detail.step));
      void refreshRecentRuns();
    } catch (err) {
      if (switchSeqRef.current === seq) {
        setRunError(err instanceof Error ? err.message : 'Không thể tiếp tục lượt chạy.');
      }
    }
  };

  const handleContinueFromStep3 = async () => {
    if (!activeRun) return;
    const targetId = activeRun.id;
    setContinuingRun(true);
    setRunError(null);
    try {
      const updated = await continueRun(targetId);
      if (selectedRunIdRef.current !== targetId) return;
      setActiveRun(updated);
      setActiveStep(4);
      void refreshRecentRuns();
    } catch (err) {
      if (selectedRunIdRef.current === targetId) {
        setRunError(err instanceof Error ? err.message : 'Không thể chuyển sang Bước 4.');
      }
    } finally {
      if (selectedRunIdRef.current === targetId) {
        setContinuingRun(false);
      }
    }
  };

  const handleRegenerateShot = async (shotIndex: number, payload: RegenerateShotPayload) => {
    if (!activeRun) return;
    const targetId = activeRun.id;
    setRegeneratingShot(true);
    try {
      const updated = await regenerateShot(targetId, shotIndex, payload);
      if (selectedRunIdRef.current !== targetId) return;
      setActiveRun(updated);
      setExportResult(null);
      void refreshRecentRuns();
    } finally {
      if (selectedRunIdRef.current === targetId) {
        setRegeneratingShot(false);
      }
    }
  };

  const handleExport = async (allowWarning: boolean) => {
    if (!activeRun) return;
    const targetId = activeRun.id;
    setExportingRun(true);
    setRunError(null);
    try {
      const res = await exportRun(targetId, allowWarning);
      if (selectedRunIdRef.current !== targetId) return;
      setExportResult(res);
      if (isNativeDesktop()) {
        await saveExportedFileNative(targetId, 'mp4', res.filename, res.warning_confirmed);
      } else {
        // Trigger direct attachment download with warning confirmation flag when required
        const downloadUrl = buildDownloadUrl(res.download_url, res.warning_confirmed, true);
        const a = document.createElement('a');
        a.href = downloadUrl;
        a.download = res.filename;
        a.rel = 'noopener';
        document.body.appendChild(a);
        a.click();
        a.remove();
      }

      void fetchRunDetail(targetId, false);
      void refreshFormulas();
      void refreshRecentRuns();
    } catch (err) {
      if (selectedRunIdRef.current === targetId) {
        setRunError(err instanceof Error ? err.message : 'Không thể xuất video.');
      }
    } finally {
      if (selectedRunIdRef.current === targetId) {
        setExportingRun(false);
      }
    }
  };

  const handleApplyFormula = (formula: TrendFormula) => {
    setPinnedFormula(formula);
    setActiveView('studio');
    setActiveStep(1);
    setRunError(null);
  };

  const handleJumpToShot = (shotIndex: number) => {
    if (!activeRun) return;
    const found = activeRun.shots.find((s) => s.shot_index === shotIndex);
    if (found) {
      setEditingShot(found);
    } else {
      setActiveStep(3);
    }
  };

  return (
    <div className="app-shell">
      <Sidebar
        activeView={activeView}
        onSelectView={setActiveView}
        charactersCount={characters.length}
        formulasCount={formulas.length}
        preflight={preflight}
      />

      <div className="workspace-main">
        {/* Mobile navigation strip */}
        <nav className="mobile-nav" aria-label="Điều hướng di động">
          <button
            type="button"
            className={`filter-pill${activeView === 'studio' ? ' is-active' : ''}`}
            onClick={() => setActiveView('studio')}
          >
            Tạo Video
          </button>
          <button
            type="button"
            className={`filter-pill${activeView === 'characters' ? ' is-active' : ''}`}
            onClick={() => setActiveView('characters')}
          >
            Nhân vật ({characters.length})
          </button>
          <button
            type="button"
            className={`filter-pill${activeView === 'library' ? ' is-active' : ''}`}
            onClick={() => setActiveView('library')}
          >
            Kho ({formulas.length})
          </button>
          <button
            type="button"
            className={`filter-pill${activeView === 'connections' ? ' is-active' : ''}`}
            onClick={() => setActiveView('connections')}
          >
            Kết nối
          </button>
        </nav>

        <TopStepperBar
          activeView={activeView}
          activeStep={activeStep}
          hasRun={Boolean(activeRun)}
          onSelectStep={(step) => {
            setActiveView('studio');
            setActiveStep(step);
          }}
          onOpenConnections={() => setActiveView('connections')}
          recentRuns={recentRuns}
          onRefreshRuns={() => void refreshRecentRuns()}
          onOpenRun={(r) => void handleOpenRecentRun(r)}
          onResumeRun={(id) => void handleResumeRun(id)}
          preflight={preflight}
          renderedTheme={renderedTheme}
          onToggleTheme={handleToggleTheme}
        />

        <main className="workspace-stage">
          {activeView === 'studio' && activeStep > 1 && runError && (
            <div className="banner banner-red" role="alert" style={{ marginBottom: 10, justifyContent: 'space-between', alignItems: 'center' }}>
              <span>{runError}</span>
              <button type="button" className="btn-quiet" onClick={() => setRunError(null)}>
                Đóng
              </button>
            </div>
          )}

          {activeView === 'studio' && activeStep === 1 && (
            <Step1Input
              characters={characters}
              pinnedFormula={pinnedFormula}
              onClearPinnedFormula={() => setPinnedFormula(null)}
              defaultRunMode={settings?.default_run_mode ?? 'auto'}
              preflight={preflight}
              onOpenConnections={() => setActiveView('connections')}
              submitting={submittingRun}
              error={runError}
              onSubmit={handleCreateRun}
            />
          )}

          {activeView === 'studio' && activeStep === 2 && activeRun && (
            <Step2Learn
              run={activeRun}
              onGoToStep3={() => setActiveStep(3)}
              onOpenLibrary={() => setActiveView('library')}
            />
          )}

          {activeView === 'studio' && activeStep === 3 && activeRun && (
            <Step3Storyboard
              run={activeRun}
              continuing={continuingRun}
              onEditShot={setEditingShot}
              onContinueToStep4={() => void handleContinueFromStep3()}
              onViewStep4={() => setActiveStep(4)}
            />
          )}

          {activeView === 'studio' && activeStep === 4 && activeRun && (
            <Step4AuditExport
              run={activeRun}
              exporting={exportingRun}
              exportResult={exportResult}
              onExport={handleExport}
              onJumpToShot={handleJumpToShot}
            />
          )}

          {activeView === 'characters' && (
            <CharactersView characters={characters} onRefresh={refreshCharacters} />
          )}

          {activeView === 'library' && (
            <TrendLibraryView
              formulas={formulas}
              qaRules={qaRules}
              onApplyFormula={handleApplyFormula}
              onRefreshRules={refreshRules}
            />
          )}

          {activeView === 'connections' && (
            <ConnectionsView
              preflight={preflight}
              settings={settings}
              refreshing={refreshingPreflight}
              onRefreshPreflight={refreshPreflight}
              onPreflightUpdated={(nextPf) => {
                setPreflight(nextPf);
                if (nextPf.settings) setSettings(nextPf.settings);
              }}
              onSettingsUpdated={(next) => {
                setSettings(next);
                setPreflight((prev) => (prev ? { ...prev, settings: next } : prev));
              }}
            />
          )}
        </main>
      </div>

      <ShotEditorDialog
        shot={editingShot}
        busy={regeneratingShot}
        onClose={() => setEditingShot(null)}
        onRegenerate={handleRegenerateShot}
      />
    </div>
  );
}
