import { describe, it, expect, vi, beforeEach, afterEach } from 'vitest';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import App from '../App';
import { normalizeVoicePreset, resolveApiUrl, subscribeRunEvents } from '../api/client';
import { ConnectionsView } from '../components/ConnectionsView';
import { ForensicsDetailDialog } from '../components/ForensicsDetailDialog';
import { RecentRunsPopover } from '../components/RecentRunsPopover';
import { ShotEditorDialog } from '../components/ShotEditorDialog';
import { Step2Learn } from '../components/Step2Learn';
import { Step4AuditExport } from '../components/Step4AuditExport';
import { TrendLibraryView } from '../components/TrendLibraryView';
import type {
  AppSettings,
  CharacterProfile,
  PreflightResult,
  QaFixRule,
  RemakeComparisonReport,
  RunDetail,
  RunSummary,
  ShotSpec,
  TrendFormula,
  VideoForensicsReport,
} from '../types';

const mockCharacters: CharacterProfile[] = [
  {
    id: 'char_linh',
    name: 'Linh',
    face_path: '/tmp/linh.png',
    body_path: null,
    face_url: '/api/characters/char_linh/media/face',
    body_url: null,
    voice_id: 'vi_female_natural',
    notes: 'Review mỹ phẩm gần gũi',
    source: 'local',
    created_at: '2026-12-28T00:00:00Z',
  },
  {
    id: 'char_nora',
    name: 'Nora',
    face_path: '/tmp/nora.png',
    body_path: null,
    face_url: '/api/characters/char_nora/media/face',
    body_url: null,
    voice_id: 'vi_female_natural',
    notes: 'Gia dụng Japandi',
    source: 'local',
    created_at: '2026-12-28T00:00:00Z',
  },
];

const mockFormulas: TrendFormula[] = [
  {
    id: 'frm_serum_01',
    source_url: 'https://www.tiktok.com/@beauty/video/111',
    category: 'Mỹ phẩm',
    title: 'Hook 0.6s cận chai serum',
    hook_pattern: 'Đưa sản phẩm sát ống kính trong 0.6s',
    pacing_sec_per_cut: 1.9,
    beat_map: [
      {
        window_label: '0–3s',
        start_sec: 0,
        end_sec: 3,
        role: 'hook',
        summary_vi: 'Cầm thẳng chai serum mở đầu',
        camera_note: 'Cận cảnh POV',
      },
    ],
    lessons: [
      {
        title: 'Hook trực diện 0.6s',
        category: 'Hook',
        insight_vi: 'Bỏ câu chào giúp giữ chân tốt hơn.',
        takeaway_vi: 'Vào thẳng sản phẩm ở khung đầu.',
      },
    ],
    why_it_works: 'Chạm đúng nỗi đau da xỉn màu và cho thấy kết cấu thật.',
    source_language: 'vi',
    duration_sec: 18,
    win_score: 7,
    usage_count: 3,
    qa_pass_first_try_count: 2,
    created_at: '2026-12-28T00:00:00Z',
  },
];

const mockRules: QaFixRule[] = [
  {
    id: 'rule_01',
    category: 'Mỹ phẩm',
    failure_type: 'scale',
    rule_en: 'Keep bottle height at 0.55x adult palm height.',
    source_note: 'Tự học từ lượt Demo Cảnh 3',
    enabled: true,
    hit_count: 2,
    created_at: '2026-12-28T00:00:00Z',
  },
];

const mockSettings: AppSettings = {
  profiles: ['default'],
  default_profile: 'default',
  default_video_model: 'omni-1.2',
  agy_model: '',
  default_voice_id: 'vi_female_natural',
  burn_subtitles: true,
  bgm_enabled: false,
  bgm_filename: null,
  bgm_volume: 0.14,
  use_chrome_cookies: false,
  default_run_mode: 'auto',
};

const mockPreflight: PreflightResult = {
  profile: 'default',
  demo_mode: false,
  ready: true,
  gflow: { installed: true, path: '/usr/local/bin/gflow', authenticated: true, credits: { balance: 1240 }, doctor: 'ok', error: null },
  agy: { installed: true, path: '/usr/local/bin/agy', version: '1.0.0', error: null },
  ffmpeg: { installed: true, path: '/usr/bin/ffmpeg' },
  ffprobe: { installed: true, path: '/usr/bin/ffprobe' },
  yt_dlp: { installed: true, path: '/usr/bin/yt-dlp' },
  native_audio: { enabled: true, provider: 'omni-1.2/veo-lite' },
  rea_video: { installed: false, path: null },
  settings: mockSettings,
};

const mockRecentRuns: RunSummary[] = [
  {
    id: 'run_active_1',
    source_url: 'https://www.tiktok.com/@shop/video/101',
    status: 'running',
    step: 2,
    run_mode: 'demo',
    video_model: 'omni-1.2',
    product_name: 'Serum Vitamin C',
    category: 'Mỹ phẩm',
    active: true,
    interrupted: false,
    exported: false,
    win_score_awarded: 0,
    qa_status: 'pending',
    progress_message: 'Đang dựng frame...',
    error: null,
    output_mp4_url: null,
    thumbnail_url: null,
    created_at: '2026-12-28T01:00:00Z',
    updated_at: '2026-12-28T01:01:00Z',
  },
  {
    id: 'run_interrupted_1',
    source_url: 'https://www.tiktok.com/@shop/video/102',
    status: 'failed',
    step: 3,
    run_mode: 'auto',
    video_model: 'omni-1.2',
    product_name: 'Nồi chiên mini',
    category: 'Gia dụng',
    active: false,
    interrupted: true,
    exported: false,
    win_score_awarded: 0,
    qa_status: 'pending',
    progress_message: 'Bị gián đoạn',
    error: 'interrupted: server restarted',
    output_mp4_url: null,
    thumbnail_url: null,
    created_at: '2026-12-28T00:30:00Z',
    updated_at: '2026-12-28T00:35:00Z',
  },
];

function makeShot(index: number): ShotSpec {
  return {
    id: `shot_${index}`,
    run_id: 'run_demo_1',
    shot_index: index,
    duration_sec: 4.5,
    estimated_duration_sec: 4.5,
    beat_role: index === 0 ? 'hook' : 'demo',
    camera_angle: 'POV tay cầm',
    label_visible: true,
    script_vi: `Lời thoại cảnh ${index + 1}`,
    background_vi: 'Bàn gỗ nắng sáng',
    image_prompt_en: 'Reference binding block for nano3',
    motion_prompt_en: 'Subtle handheld push-in',
    resolution: '2K',
    frame_path: `/tmp/shot_${index}.png`,
    frame_url: `/api/runs/run_demo_1/media/frames/shot_${index}.png`,
    clip_path: `/tmp/shot_${index}.mp4`,
    clip_url: `/api/runs/run_demo_1/media/clips/shot_${index}.mp4`,
    tts_path: `/tmp/shot_${index}.mp3`,
    tts_url: `/api/runs/run_demo_1/media/tts/shot_${index}.mp3`,
    qa1_result: {
      passed: true,
      product_identity: 96,
      label_visible: true,
      label_text_legibility: 92,
      scale_accuracy: 95,
      anatomy_and_artifacts: true,
      policy_visual_clean: true,
      failure_type: '',
      notes_vi: 'Đạt chuẩn',
      patch_instruction: '',
    },
    qa1_retries: index === 2 ? 1 : 0,
    qa2_status: 'passed',
    qa2_retries: 0,
    status: 'ready',
  };
}

function makeRunDetail(overrides: Partial<RunDetail> = {}): RunDetail {
  return {
    id: 'run_demo_1',
    source_url: 'https://www.tiktok.com/@beauty/video/745291038472',
    source_video_path: null,
    source_duration_sec: 18,
    source_language: 'vi',
    contact_sheet_path: null,
    contact_sheet_url: null,
    source_video_url: null,
    pinned_formula_id: null,
    learned_formula_id: 'frm_serum_01',
    character_mode: 'auto_pov',
    character_id: null,
    custom_product_photos: [],
    custom_product_note: '',
    extra_note: '',
    profile_name: 'default',
    flow_project_id: 'proj_1',
    status: 'completed',
    step: 4,
    pause_at_step3: false,
    run_mode: 'demo',
    video_model: 'omni-1.2',
    output_mp4: '/tmp/final.mp4',
    output_mp4_url: '/api/runs/run_demo_1/media/output/final.mp4',
    output_srt: '/tmp/final.srt',
    output_srt_url: '/api/runs/run_demo_1/media/output/final.srt',
    output_ass: '/tmp/final.ass',
    output_ass_url: '/api/runs/run_demo_1/media/output/final.ass',
    bundle_zip_url: '/api/runs/run_demo_1/bundle.zip',
    product_lock: {
      category: 'Mỹ phẩm',
      product_name: 'Serum Vitamin C 15%',
      reference_images: ['/tmp/ref1.png'],
      reference_image_urls: ['/api/runs/run_demo_1/media/product_refs/ref1.png'],
      exact_label_text: ['VITAMIN C', '15% SERUM'],
      geometry: 'Chai thủy tinh trụ tròn',
      colors_materials: 'Nâu hổ phách, nắp đen mờ',
      estimated_dimensions_cm: { height: 9.5, width: 3.2, depth: 3.2 },
      scale_anchors: { hand_height_ratio: 0.55, prop_comparison: '2/3 lon 330ml' },
      immutable_invariants: ['Giữ nguyên chữ nhãn'],
      source_origin: 'source_video',
    },
    lessons: mockFormulas[0].lessons,
    narrative_beats: mockFormulas[0].beat_map,
    qa_status: 'passed',
    qa2_result: {
      passed: true,
      temporal_product_consistency: true,
      audio_policy_clean: true,
      watermark_free: true,
      visual_flow_and_pacing: true,
      retry_route: 'none',
      hard_blocked: false,
      has_soft_warnings: false,
      flagged_shot_indices: [],
      issues_vi: [],
      summary_vi: 'Đạt chuẩn 4/4 hạng mục.',
    },
    progress_message: 'Hoàn tất',
    exported: false,
    win_score_awarded: 0,
    error: null,
    created_at: '2026-12-28T01:00:00Z',
    updated_at: '2026-12-28T01:02:00Z',
    shots: [makeShot(0), makeShot(1), makeShot(2), makeShot(3)],
    active: false,
    interrupted: false,
    pinned_formula: null,
    learned_formula: mockFormulas[0],
    formula: mockFormulas[0],
    events: [],
    ...overrides,
  };
}

function mockFetchImplementation(customHandler?: (url: string, init?: RequestInit) => Response | Promise<Response> | null) {
  return vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = typeof input === 'string' ? input : input.toString();
    if (customHandler) {
      const handled = await customHandler(url, init);
      if (handled) return handled;
    }
    if (url.startsWith('/api/characters')) {
      return new Response(JSON.stringify(mockCharacters), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    if (url.startsWith('/api/library/formulas')) {
      return new Response(JSON.stringify(mockFormulas), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    if (url.startsWith('/api/library/qa-rules')) {
      return new Response(JSON.stringify(mockRules), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    if (url.startsWith('/api/preflight')) {
      return new Response(JSON.stringify(mockPreflight), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    if (url.startsWith('/api/settings')) {
      return new Response(JSON.stringify(mockSettings), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    if (url.startsWith('/api/runs?')) {
      return new Response(JSON.stringify(mockRecentRuns), { status: 200, headers: { 'Content-Type': 'application/json' } });
    }
    return new Response(JSON.stringify({}), { status: 200, headers: { 'Content-Type': 'application/json' } });
  });
}

describe('VideoLab Cupertino 4-Step Studio', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    window.localStorage.clear();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it('renders 4-item sidebar and 4-step segmented bar', async () => {
    vi.stubGlobal('fetch', mockFetchImplementation());
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    expect(within(nav).getByRole('button', { name: /Tạo Video Affiliate/i })).toBeInTheDocument();
    expect(within(nav).getByRole('button', { name: /Kho Nhân Vật/i })).toBeInTheDocument();
    expect(within(nav).getByRole('button', { name: /Kho Xu Hướng/i })).toBeInTheDocument();
    expect(within(nav).getByRole('button', { name: /Kết nối & Tín dụng/i })).toBeInTheDocument();

    const tablist = screen.getByRole('tablist', { name: /4 bước/i });
    expect(within(tablist).getByRole('tab', { name: /1\.\s*Nhập link/i })).toBeInTheDocument();
    expect(within(tablist).getByRole('tab', { name: /2\.\s*Học & Kịch bản/i })).toBeInTheDocument();
    expect(within(tablist).getByRole('tab', { name: /3\.\s*Bảng cảnh/i })).toBeInTheDocument();
    expect(within(tablist).getByRole('tab', { name: /4\.\s*Kiểm duyệt & Xuất/i })).toBeInTheDocument();

    expect(await screen.findByText(/gflow · Sẵn sàng/i)).toBeInTheDocument();
  });

  it('supports Step 1 progressive controls and default 1-link JSON submit', async () => {
    const capturedCalls: Array<{ url: string; init?: RequestInit }> = [];
    const fetchMock = mockFetchImplementation((url, init) => {
      if (url === '/api/runs' && init?.method === 'POST') {
        capturedCalls.push({ url, init });
        return new Response(
          JSON.stringify(makeRunDetail({ step: 2, status: 'running', active: true })),
          { status: 201, headers: { 'Content-Type': 'application/json' } },
        );
      }
      return null;
    });
    vi.stubGlobal('fetch', fetchMock);
    const user = userEvent.setup();
    render(<App />);

    const select = await screen.findByLabelText(/Nhân vật/i);
    await waitFor(() => {
      expect(within(select).getByRole('option', { name: /Linh/i })).toBeInTheDocument();
    });
    expect(within(select).getByRole('option', { name: /Tự động \(Tay cầm \/ POV\)/i })).toBeInTheDocument();
    expect(within(select).getByRole('option', { name: /Tự sinh gương mặt AI mới/i })).toBeInTheDocument();
    expect(within(select).getByRole('option', { name: /Nora/i })).toBeInTheDocument();

    // Product highlight input is hidden until custom photo is attached
    expect(screen.queryByLabelText(/Tên \/ Điểm nổi bật SP/i)).not.toBeInTheDocument();

    const urlInput = screen.getByLabelText(/Đường dẫn video TikTok mẫu/i);
    await user.type(urlInput, 'https://www.tiktok.com/@beauty/video/745291038472');
    await user.click(screen.getByRole('button', { name: /Tạo video ngay/i }));

    await waitFor(() => {
      expect(capturedCalls).toHaveLength(1);
    });
    const reqInit = capturedCalls[0].init!;
    expect((reqInit.headers as Record<string, string>)['Content-Type']).toBe('application/json');
    const body = JSON.parse(String(reqInit.body));
    expect(body.source_url).toBe('https://www.tiktok.com/@beauty/video/745291038472');
    expect(body.character_mode).toBe('auto_pov');
    expect(body.custom_product_photos).toEqual([]);

    // Attaching a custom product photo reveals Tên / Điểm nổi bật SP
    await user.click(screen.getByRole('tab', { name: /1\.\s*Nhập link/i }));
    const photoInput = screen.getByLabelText(/Tải ảnh sản phẩm/i);
    const file = new File(['png-bytes'], 'product.png', { type: 'image/png' });
    await user.upload(photoInput, file);
    expect(await screen.findByLabelText(/Tên \/ Điểm nổi bật SP/i)).toBeInTheDocument();
  });

  it('pins a formula from Kho Xu Hướng and sends pinned_formula_id on Step 1 submit', async () => {
    const capturedBodies: Array<Record<string, unknown>> = [];
    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url, init) => {
        if (url === '/api/runs' && init?.method === 'POST') {
          capturedBodies.push(JSON.parse(String(init.body)));
          return new Response(
            JSON.stringify(makeRunDetail({ step: 2, status: 'running', pinned_formula_id: 'frm_serum_01' })),
            { status: 201, headers: { 'Content-Type': 'application/json' } },
          );
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    await user.click(within(nav).getByRole('button', { name: /Kho Xu Hướng/i }));

    const applyBtn = await screen.findByRole('button', { name: /Áp dụng vào Bước 1/i });
    await user.click(applyBtn);

    // Navigates back to Step 1 with pinned chip displayed
    expect(await screen.findByText(/Hook 0\.6s cận chai serum/i)).toBeInTheDocument();

    const urlInput = screen.getByLabelText(/Đường dẫn video TikTok mẫu/i);
    await user.type(urlInput, 'https://www.tiktok.com/@beauty/video/9999');
    await user.click(screen.getByRole('button', { name: /Tạo video ngay/i }));

    await waitFor(() => {
      expect(capturedBodies).toHaveLength(1);
    });
    expect(capturedBodies[0].pinned_formula_id).toBe('frm_serum_01');
  });

  it('uses native <dialog closedby="any"> without role="dialog" or aria-modal and submits 0-based shot_index', async () => {
    const onRegenerate = vi.fn().mockResolvedValue(undefined);
    const onClose = vi.fn();
    const showModalSpy = vi.spyOn(HTMLDialogElement.prototype, 'showModal');
    const shot = makeShot(2); // 0-based index 2 -> human label "Cảnh 3"

    const user = userEvent.setup();
    const { container } = render(
      <ShotEditorDialog
        shot={shot}
        busy={false}
        onClose={onClose}
        onRegenerate={onRegenerate}
      />,
    );

    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    expect(dialog).toHaveAttribute('closedby', 'any');
    expect(dialog).not.toHaveAttribute('role');
    expect(dialog).not.toHaveAttribute('aria-modal');
    expect(showModalSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByText(/Chỉnh sửa Cảnh 3/i)).toBeInTheDocument();

    const scriptBox = screen.getByLabelText(/Lời thoại/i);
    await user.clear(scriptBox);
    await user.type(scriptBox, 'Lời thoại mới cho cảnh 3');
    await user.click(screen.getByRole('button', { name: /Tạo lại cảnh này/i }));

    await waitFor(() => {
      expect(onRegenerate).toHaveBeenCalledWith(2, expect.objectContaining({
        script_vi: 'Lời thoại mới cho cảnh 3',
      }));
    });
  });

  it('hard-disables MP4 & ZIP export on policy_blocked and gates soft warnings behind checkbox', async () => {
    const onExport = vi.fn().mockResolvedValue(undefined);
    const blockedRun = makeRunDetail({
      status: 'policy_blocked',
      bundle_zip_url: null,
      qa2_result: {
        passed: false,
        temporal_product_consistency: true,
        audio_policy_clean: false,
        watermark_free: true,
        visual_flow_and_pacing: true,
        retry_route: 'audio_policy',
        hard_blocked: true,
        has_soft_warnings: false,
        flagged_shot_indices: [1],
        issues_vi: ['Phát hiện từ cam kết tuyệt đối 100%'],
        summary_vi: 'Chặn cứng do vi phạm chính sách thoại.',
      },
    });

    const { rerender } = render(
      <Step4AuditExport
        run={blockedRun}
        exporting={false}
        exportResult={null}
        onExport={onExport}
        onJumpToShot={vi.fn()}
      />,
    );

    const mp4Btn = screen.getByRole('button', { name: /Xuất video hoàn chỉnh \(\.mp4\)/i });
    expect(mp4Btn).toBeDisabled();
    const zipBtn = screen.queryByRole('link', { name: /Tải gói clip/i });
    expect(zipBtn).toBeNull();

    const warningRun = makeRunDetail({
      status: 'completed_with_warnings',
      qa2_result: {
        passed: false,
        temporal_product_consistency: false,
        audio_policy_clean: true,
        watermark_free: true,
        visual_flow_and_pacing: true,
        retry_route: 'motion_morph',
        hard_blocked: false,
        has_soft_warnings: true,
        flagged_shot_indices: [2],
        issues_vi: ['Hơi rung nhẹ ở cảnh 3'],
        summary_vi: 'Còn cảnh báo mềm chuyển động.',
      },
    });

    const user = userEvent.setup();
    rerender(
      <Step4AuditExport
        run={warningRun}
        exporting={false}
        exportResult={null}
        onExport={onExport}
        onJumpToShot={vi.fn()}
      />,
    );

    const warningMp4Btn = screen.getByRole('button', { name: /Xuất video hoàn chỉnh \(\.mp4\)/i });
    expect(warningMp4Btn).toBeDisabled();

    const checkbox = screen.getByRole('checkbox', {
      name: /Tôi hiểu cảnh báo và vẫn muốn xuất \(\+0 win_score\)/i,
    });
    await user.click(checkbox);
    expect(warningMp4Btn).toBeEnabled();
    await user.click(warningMp4Btn);
    expect(onExport).toHaveBeenCalledWith(true);
  });

  it('distinguishes running vs interrupted runs in RecentRunsPopover', async () => {
    vi.stubGlobal('fetch', mockFetchImplementation());
    const user = userEvent.setup();
    render(<App />);

    const trigger = screen.getByRole('button', { name: /Gần đây/i });
    await user.click(trigger);

    expect(await screen.findByText('Serum Vitamin C')).toBeInTheDocument();
    expect(screen.getByText('Đang chạy')).toBeInTheDocument();
    expect(screen.getByText('Nồi chiên mini')).toBeInTheDocument();
    expect(screen.getByText(/Gián đoạn/i)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Tiếp tục/i })).toBeInTheDocument();
  });

  it('does not double-count win_score after export refresh sets exported=true', () => {
    const exportedRun = makeRunDetail({
      status: 'completed',
      exported: true,
      win_score_awarded: 3,
    });
    render(
      <Step4AuditExport
        run={exportedRun}
        exporting={false}
        exportResult={{
          download_url: '/api/runs/run_demo_1/media/output/final.mp4',
          filename: 'videolab-run_demo_1.mp4',
          win_score_delta: 2,
          warning_confirmed: false,
          exported: true,
          bundle_zip_url: '/api/runs/run_demo_1/bundle.zip',
        }}
        onExport={vi.fn()}
        onJumpToShot={vi.fn()}
      />,
    );

    expect(screen.getByText('win_score +3')).toBeInTheDocument();
    expect(screen.queryByText('win_score +5')).not.toBeInTheDocument();
  });

  it('shows Chờ duyệt B3 and Cần sửa cảnh over interrupted and hides Tiếp tục on needs_frame_fix', async () => {
    const mixedRuns: RunSummary[] = [
      {
        ...mockRecentRuns[1],
        id: 'run_paused_1',
        product_name: 'Son dưỡng môi',
        status: 'paused_step3',
        interrupted: true,
        active: false,
      },
      {
        ...mockRecentRuns[1],
        id: 'run_fix_1',
        product_name: 'Bình giữ nhiệt',
        status: 'needs_frame_fix',
        interrupted: true,
        active: false,
      },
    ];
    const user = userEvent.setup();
    render(
      <RecentRunsPopover
        runs={mixedRuns}
        onRefresh={vi.fn()}
        onOpenRun={vi.fn()}
        onResumeRun={vi.fn()}
      />,
    );

    await user.click(screen.getByRole('button', { name: /Gần đây/i }));
    expect(screen.getByText('Chờ duyệt B3')).toBeInTheDocument();
    expect(screen.getByText('Cần sửa cảnh')).toBeInTheDocument();
    expect(screen.queryByText('Gián đoạn')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Tiếp tục/i })).not.toBeInTheDocument();
  });

  it('closes EventSource immediately on paused_step3 and needs_frame_fix events', () => {
    const instances: FakeES[] = [];
    class FakeES {
      url: string;
      closed = false;
      listeners = new Map<string, Array<(ev: MessageEvent) => void>>();
      onerror: ((ev: Event) => void) | null = null;
      onmessage: ((ev: MessageEvent) => void) | null = null;
      constructor(url: string) {
        this.url = url;
        instances.push(this);
      }
      addEventListener(name: string, fn: (ev: MessageEvent) => void) {
        const list = this.listeners.get(name) ?? [];
        list.push(fn);
        this.listeners.set(name, list);
      }
      emit(name: string, data: unknown) {
        const ev = new MessageEvent(name, { data: JSON.stringify(data) });
        for (const fn of this.listeners.get(name) ?? []) fn(ev);
      }
      close() {
        this.closed = true;
      }
    }
    vi.stubGlobal('EventSource', FakeES);
    const onPoll = vi.fn();

    const unsub1 = subscribeRunEvents('run_1', vi.fn(), onPoll);
    instances[0].emit('paused_step3', {
      seq: 1,
      type: 'paused_step3',
      run_id: 'run_1',
      step: 3,
      status: 'paused_step3',
      message: 'Paused',
      data: {},
    });
    expect(instances[0].closed).toBe(true);
    unsub1();

    const unsub2 = subscribeRunEvents('run_2', vi.fn(), onPoll);
    instances[1].emit('needs_frame_fix', {
      seq: 2,
      type: 'needs_frame_fix',
      run_id: 'run_2',
      step: 3,
      status: 'needs_frame_fix',
      message: 'Needs fix',
      data: {},
    });
    expect(instances[1].closed).toBe(true);
    expect(onPoll).not.toHaveBeenCalled();
    unsub2();
  });

  it('renders inline <video> with cache-bust src and appends allow_warning=true on warning download/ZIP links', async () => {
    const warningRun = makeRunDetail({
      status: 'completed_with_warnings',
      updated_at: '2026-12-28T05:00:00Z',
      qa2_result: {
        passed: false,
        temporal_product_consistency: false,
        audio_policy_clean: true,
        watermark_free: true,
        visual_flow_and_pacing: true,
        retry_route: 'motion_morph',
        hard_blocked: false,
        has_soft_warnings: true,
        flagged_shot_indices: [2],
        issues_vi: ['Hơi rung nhẹ'],
        summary_vi: 'Còn cảnh báo mềm.',
      },
    });
    const { container } = render(
      <Step4AuditExport
        run={warningRun}
        exporting={false}
        exportResult={{
          download_url: '/api/runs/run_demo_1/media/output/final.mp4',
          filename: 'videolab-run_demo_1.mp4',
          win_score_delta: 0,
          warning_confirmed: true,
          exported: true,
          bundle_zip_url: '/api/runs/run_demo_1/bundle.zip',
        }}
        onExport={vi.fn()}
        onJumpToShot={vi.fn()}
      />,
    );

    const video = container.querySelector('video');
    expect(video).not.toBeNull();
    expect(video).toHaveAttribute('controls');
    expect(video).toHaveAttribute('playsinline');
    expect(video?.getAttribute('src')).toBe(
      `/api/runs/run_demo_1/media/output/final.mp4?v=${encodeURIComponent('2026-12-28T05:00:00Z')}`,
    );

    const mp4Link = screen.getByRole('link', { name: /Tải lại MP4/i });
    expect(mp4Link.getAttribute('href')).toContain('download=1');
    expect(mp4Link.getAttribute('href')).toContain('allow_warning=true');

    const zipLink = screen.getByRole('link', { name: /Tải gói clip/i });
    expect(zipLink.getAttribute('href')).toBe('/api/runs/run_demo_1/bundle.zip?allow_warning=true');
  });

  it('omits unchanged image_prompt_en on background_vi edits and preserves it on script_vi-only edits', async () => {
    const user = userEvent.setup();
    const onRegenerate = vi.fn().mockResolvedValue(undefined);
    const shot = makeShot(0);
    // jsdom lacks HTMLDialogElement.showModal/close
    const origShow = HTMLDialogElement.prototype.showModal;
    const origClose = HTMLDialogElement.prototype.close;
    HTMLDialogElement.prototype.showModal = function () {
      this.setAttribute('open', '');
    };
    HTMLDialogElement.prototype.close = function () {
      this.removeAttribute('open');
      this.dispatchEvent(new Event('close'));
    };

    try {
      const { rerender } = render(
        <ShotEditorDialog
          shot={shot}
          busy={false}
          onClose={vi.fn()}
          onRegenerate={onRegenerate}
        />,
      );

      const bgInput = await screen.findByDisplayValue('Bàn gỗ nắng sáng');
      await user.clear(bgInput);
      await user.type(bgInput, 'Bàn đá cẩm thạch tối giản');
      await user.click(screen.getByRole('button', { name: /Tạo lại cảnh này/i }));

      await waitFor(() => expect(onRegenerate).toHaveBeenCalledTimes(1));
      const [idx, bgPayload] = onRegenerate.mock.calls[0];
      expect(idx).toBe(0);
      expect(bgPayload.background_vi).toBe('Bàn đá cẩm thạch tối giản');
      expect('image_prompt_en' in bgPayload).toBe(false);

      // Re-open with a fresh shot object and edit only script_vi: prompt must be preserved.
      const shot2 = { ...shot, id: 'shot_0_script_only' };
      rerender(
        <ShotEditorDialog
          shot={shot2}
          busy={false}
          onClose={vi.fn()}
          onRegenerate={onRegenerate}
        />,
      );
      const scriptInput = await screen.findByDisplayValue('Lời thoại cảnh 1');
      await user.clear(scriptInput);
      await user.type(scriptInput, 'Lời thoại mới tự nhiên hơn');
      await user.click(screen.getByRole('button', { name: /Tạo lại cảnh này/i }));

      await waitFor(() => expect(onRegenerate).toHaveBeenCalledTimes(2));
      const [, scriptPayload] = onRegenerate.mock.calls[1];
      expect(scriptPayload.script_vi).toBe('Lời thoại mới tự nhiên hơn');
      expect(scriptPayload.image_prompt_en).toBe(shot2.image_prompt_en);
    } finally {
      HTMLDialogElement.prototype.showModal = origShow;
      HTMLDialogElement.prototype.close = origClose;
    }
  });

  it('shows native-audio without requiring edge-tts and saves burn_subtitles + native voice preset', async () => {
    let savedPatch: Record<string, unknown> | null = null;
    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url, init) => {
        if (url === '/api/settings' && init?.method === 'PUT') {
          savedPatch = JSON.parse(String(init.body));
          return new Response(
            JSON.stringify({ ...mockSettings, ...savedPatch }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    await user.click(within(nav).getByRole('button', { name: /Kết nối & Tín dụng/i }));

    expect(await screen.findByText('native-audio')).toBeInTheDocument();
    expect(screen.queryByText(/^edge-tts$/i)).not.toBeInTheDocument();

    const voiceSelect = screen.getByLabelText(/Âm thanh & giọng gốc trong video/i);
    await user.selectOptions(voiceSelect, 'asmr_no_voice');

    const subCheckbox = screen.getByRole('checkbox', {
      name: /Đóng phụ đề tiếng Việt \(\.ass\) lên video/i,
    });
    expect(subCheckbox).toBeChecked();
    await user.click(subCheckbox);
    expect(subCheckbox).not.toBeChecked();

    await user.click(screen.getByRole('button', { name: /Lưu cài đặt/i }));

    await waitFor(() => {
      expect(savedPatch).not.toBeNull();
    });
    expect(savedPatch).toMatchObject({
      default_voice_id: 'asmr_no_voice',
      burn_subtitles: false,
    });
  });

  it('prefixes relative /api URLs with window.__VIDEOLAB_API_BASE__ in Tauri mode and maps legacy voice IDs', () => {
    const win = window as unknown as { __VIDEOLAB_API_BASE__?: string };
    expect(resolveApiUrl('/api/runs/1/media/output/final.mp4')).toBe('/api/runs/1/media/output/final.mp4');
    try {
      win.__VIDEOLAB_API_BASE__ = 'http://127.0.0.1:49321/';
      expect(resolveApiUrl('/api/runs/1/media/output/final.mp4')).toBe(
        'http://127.0.0.1:49321/api/runs/1/media/output/final.mp4',
      );
      expect(resolveApiUrl('https://cdn.example.com/a.png')).toBe('https://cdn.example.com/a.png');
    } finally {
      delete win.__VIDEOLAB_API_BASE__;
    }

    expect(normalizeVoicePreset('vi-VN-HoaiMyNeural')).toBe('vi_female_natural');
    expect(normalizeVoicePreset('vi-VN-NamMinhNeural')).toBe('vi_male_natural');
    expect(normalizeVoicePreset('asmr_no_voice')).toBe('asmr_no_voice');
  });

  it('shows inline Step 1 readiness hint with quick Demo and Connections actions when gflow is missing', async () => {
    const missingGflow: PreflightResult = {
      ...mockPreflight,
      ready: false,
      gflow: { installed: false, path: null, authenticated: false, credits: null, doctor: null, error: null },
    };
    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url) => {
        if (url.startsWith('/api/preflight')) {
          return new Response(JSON.stringify(missingGflow), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          });
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    expect(await screen.findByText(/gflow-cli chưa cài/i)).toBeInTheDocument();
    const demoQuickBtn = screen.getByRole('button', { name: /Dùng thử Demo nhanh/i });
    const connQuickBtn = screen.getByRole('button', { name: /Mở Kết nối & Tín dụng/i });
    expect(demoQuickBtn).toBeInTheDocument();
    expect(connQuickBtn).toBeInTheDocument();

    await user.click(demoQuickBtn);
    const demoToggle = screen.getByRole('button', { name: /^Demo nhanh$/i });
    expect(demoToggle).toHaveAttribute('aria-pressed', 'true');

    // Re-open auto mode to verify Connections navigation button
    await user.click(screen.getByRole('button', { name: /^Tự động$/i }));
    await user.click(await screen.findByRole('button', { name: /Mở Kết nối & Tín dụng/i }));
    expect(await screen.findByRole('heading', { name: /Trạng thái công cụ cục bộ/i })).toBeInTheDocument();
  });

  it('shows ffmpeg missing hint on Step 1 without offering Demo quick-switch', async () => {
    const missingFfmpeg: PreflightResult = {
      ...mockPreflight,
      ready: false,
      ffmpeg: { installed: false, path: null },
      ffprobe: { installed: false, path: null },
    };
    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url) => {
        if (url.startsWith('/api/preflight')) {
          return new Response(JSON.stringify(missingFfmpeg), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          });
        }
        return null;
      }),
    );

    render(<App />);

    expect(await screen.findByText(/ffmpeg chưa có trên PATH/i)).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Dùng thử Demo nhanh/i })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Mở Kết nối & Tín dụng/i })).toBeInTheDocument();
  });

  it('supports 1-click Auto-Install Missing Tools and Google Flow Login in ConnectionsView', async () => {
    let toolsInstalled = false;
    let loginCalls = 0;

    const incompletePreflight: PreflightResult = {
      ...mockPreflight,
      ready: false,
      gflow: {
        installed: true,
        path: '/Users/dev/.local/bin/gflow',
        authenticated: false,
        credits: null,
        doctor: null,
        error: 'Not signed in. Run gflow auth login --browser chrome',
      },
      ffmpeg: { installed: false, path: null },
      ffprobe: { installed: false, path: null },
      yt_dlp: { installed: false, path: null },
    };

    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url, init) => {
        if (url === '/api/preflight/install-tools' && init?.method === 'POST') {
          toolsInstalled = true;
          return new Response(
            JSON.stringify({
              ...incompletePreflight,
              ffmpeg: { installed: true, path: '/Users/dev/Library/Application Support/VideoLab Studio/bin/ffmpeg' },
              ffprobe: { installed: true, path: '/Users/dev/Library/Application Support/VideoLab Studio/bin/ffprobe' },
              yt_dlp: { installed: true, path: '/Users/dev/Library/Application Support/VideoLab Studio/bin/yt-dlp' },
              installed_tools: ['ffmpeg', 'ffprobe', 'yt-dlp'],
            }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        if (url === '/api/preflight/gflow-login' && init?.method === 'POST') {
          loginCalls += 1;
          return new Response(
            JSON.stringify({
              launched: true,
              profile: 'default',
              message: 'Đã mở Google Chrome để đăng nhập Google Flow. Sau khi đăng nhập xong, hãy bấm Kiểm tra lại.',
            }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        if (url.startsWith('/api/preflight')) {
          return new Response(
            JSON.stringify(
              toolsInstalled
                ? {
                    ...mockPreflight,
                    installed_tools: ['ffmpeg', 'ffprobe', 'yt-dlp'],
                  }
                : incompletePreflight,
            ),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    await user.click(within(nav).getByRole('button', { name: /Kết nối & Tín dụng/i }));

    const loginBtn = await screen.findByRole('button', { name: /Đăng nhập Google Flow/i });
    await user.click(loginBtn);
    expect(loginCalls).toBe(1);
    expect(await screen.findByText(/Đã mở Google Chrome để đăng nhập Google Flow/i)).toBeInTheDocument();

    const installBtn = screen.getByRole('button', { name: /Tự động cài công cụ thiếu/i });
    await user.click(installBtn);

    expect(
      await screen.findByText(/Đã tự động tải và cài đặt: ffmpeg, ffprobe, yt-dlp/i),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Tự động cài công cụ thiếu/i })).not.toBeInTheDocument();
  });

  const sampleForensicsReport: VideoForensicsReport = {
    schema_version: 1,
    duration_sec: 9.0,
    width: 1080,
    height: 1920,
    fps: 30,
    has_audio: true,
    truncated: false,
    avg_shot_sec: 4.5,
    transition_counts: { start: 1, fade_black: 1 },
    production_guess: {
      kind: 'live_action',
      confidence: 0.86,
      evidence_vi: ['Độ nhiễu cảm biến ổn định phù hợp quay thật.'],
    },
    audio: {
      duration_sec: 9.0,
      rms_dbfs: -16.2,
      peak_dbfs: -1.4,
      silent_ratio: 0.08,
      speech_ratio: 0.72,
      voice_segments: [{ start_sec: 0.2, end_sec: 6.7 }],
      music_present: true,
      bpm: 124,
      beat_times_sec: [0.5, 1.0, 1.5],
      beat_sync_ratio: 0.75,
      sfx_hits: [{ t_sec: 4.5, kind: 'whoosh', strength: 0.8, near_cut: true }],
    },
    candidate_frames: [
      { timestamp_sec: 1.2, shot_index: 0, sharpness: 142.5, safe_zone_score: 0.91, motion_blur_penalty: 0.05 },
    ],
    shots: [
      {
        shot_index: 0,
        start_sec: 0,
        end_sec: 4.5,
        duration_sec: 4.5,
        transition_in: 'start',
        camera: { kind: 'push_in', net_zoom_pct: 8.4, pan_x_pct: 0.2, pan_y_pct: -0.1, stability_score: 0.92 },
        motion_regime: 'anchored_pose',
        dup_frame_ratio: 0.02,
        spatial: {
          sharpness: 140.2,
          noise_sigma: 2.1,
          flat_ratio: 0.12,
          palette95: 48,
          saturation: 0.44,
          safe_zone_clean_score: 0.9,
        },
        has_speech: true,
        rms_dbfs: -15.8,
        peak_frame_sec: 1.2,
      },
      {
        shot_index: 1,
        start_sec: 4.5,
        end_sec: 9.0,
        duration_sec: 4.5,
        transition_in: 'fade_black',
        camera: { kind: 'static', net_zoom_pct: 0.3, pan_x_pct: 0.0, pan_y_pct: 0.0, stability_score: 0.98 },
        motion_regime: 'articulated_action',
        dup_frame_ratio: 0.04,
        spatial: {
          sharpness: 128.7,
          noise_sigma: 2.3,
          flat_ratio: 0.15,
          palette95: 52,
          saturation: 0.41,
          safe_zone_clean_score: 0.87,
        },
        has_speech: false,
        rms_dbfs: -18.5,
        peak_frame_sec: 6.1,
      },
    ],
    analysis_ms: 412,
    warnings: [],
  };

  const sampleComparisonReport: RemakeComparisonReport = {
    compared_against: 'source_video',
    overall_match_score: 92,
    pacing_score: 90,
    camera_motion_score: 88,
    audio_score: 96,
    source_avg_shot_sec: 4.5,
    output_avg_shot_sec: 4.7,
    source_bpm: 124,
    output_bpm: 122,
    source_speech_ratio: 0.72,
    output_speech_ratio: 0.7,
    shot_rows: [
      {
        shot_index: 0,
        source_camera: 'push_in',
        output_camera: 'push_in',
        source_duration_sec: 4.5,
        output_duration_sec: 4.6,
        dup_frame_ratio: 0.03,
        rms_dbfs: -16.1,
        status: 'match',
        note_vi: 'Nhịp và chuyển động khớp tốt.',
      },
      {
        shot_index: 1,
        source_camera: 'static',
        output_camera: 'static',
        source_duration_sec: 4.5,
        output_duration_sec: 4.8,
        dup_frame_ratio: 0.84,
        rms_dbfs: -52.0,
        status: 'warn',
        note_vi: 'Cảnh hơi ít chuyển động và âm lượng thấp.',
      },
    ],
    anomalies: [
      {
        code: 'frozen_clip',
        shot_index: 1,
        severity: 'warn',
        message_vi: 'Cảnh 2 có tỷ lệ lặp khung hình cao (84%).',
      },
      {
        code: 'silent_speech_clip',
        shot_index: null,
        severity: 'info',
        message_vi: 'Đoạn có thoại cần kiểm tra lại âm lượng gốc.',
      },
    ],
  };

  it('opens ForensicsDetailDialog from Step2Learn with metrics, audio strip, and Vietnamese shot labels', async () => {
    const showModalSpy = vi.spyOn(HTMLDialogElement.prototype, 'showModal');
    const closeSpy = vi.spyOn(HTMLDialogElement.prototype, 'close');
    const user = userEvent.setup();

    const loadingRun = makeRunDetail({ active: true, source_forensics: null });
    const { rerender, container } = render(
      <Step2Learn run={loadingRun} onGoToStep3={vi.fn()} onOpenLibrary={vi.fn()} />,
    );
    const loadingBtn = screen.getByRole('button', { name: /Đang đo thông số\.\.\./i });
    expect(loadingBtn).toBeDisabled();

    const readyRun = makeRunDetail({ active: false, source_forensics: sampleForensicsReport });
    rerender(<Step2Learn run={readyRun} onGoToStep3={vi.fn()} onOpenLibrary={vi.fn()} />);

    const openBtn = screen.getByRole('button', { name: /Xem mổ xẻ chi tiết/i });
    expect(openBtn).toBeEnabled();
    await user.click(openBtn);

    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    expect(dialog).toHaveAttribute('closedby', 'any');
    expect(dialog).not.toHaveAttribute('role');
    expect(dialog).not.toHaveAttribute('aria-modal');
    expect(showModalSpy).toHaveBeenCalledTimes(1);

    const scope = within(dialog!);
    expect(scope.getByText(/4\.5s\/cảnh/i)).toBeInTheDocument();
    expect(scope.getByText(/124 BPM/i)).toBeInTheDocument();
    expect(scope.getByText(/75%/i)).toBeInTheDocument();
    expect(scope.getByText('Quay thật')).toBeInTheDocument();
    expect(scope.getByText(/-16\.2 dBFS/i)).toBeInTheDocument();
    expect(scope.getByText(/Đẩy vào/i)).toBeInTheDocument();
    expect(scope.getByRole('cell', { name: 'Mờ đen' })).toBeInTheDocument();

    const rows = scope.getAllByRole('row');
    expect(rows.length).toBeGreaterThanOrEqual(3); // 1 header + 2 shots

    await user.click(scope.getByRole('button', { name: /^Đóng$/i }));
    expect(closeSpy).toHaveBeenCalled();
  });

  it('shows Chi tiết mổ xẻ only on TrendLibraryView cards with forensics data', async () => {
    const showModalSpy = vi.spyOn(HTMLDialogElement.prototype, 'showModal');
    const user = userEvent.setup();
    const formulas: TrendFormula[] = [
      { ...mockFormulas[0], id: 'frm_with_forensics', title: 'Công thức có mổ xẻ', forensics: sampleForensicsReport },
      { ...mockFormulas[0], id: 'frm_legacy', title: 'Công thức cũ', forensics: null },
    ];

    const { container } = render(
      <TrendLibraryView
        formulas={formulas}
        qaRules={mockRules}
        onApplyFormula={vi.fn()}
        onRefreshRules={vi.fn()}
      />,
    );

    const detailButtons = screen.getAllByRole('button', { name: /Chi tiết mổ xẻ/i });
    expect(detailButtons).toHaveLength(1);

    await user.click(detailButtons[0]);
    expect(showModalSpy).toHaveBeenCalledTimes(1);

    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    expect(within(dialog!).getByText(/Công thức có mổ xẻ/i)).toBeInTheDocument();
    expect(within(dialog!).getByText(/Đẩy vào/i)).toBeInTheDocument();
  });

  it('opens RemakeCompareDialog from Step4AuditExport with match badge, 3 pillars, anomalies, and Sửa Cảnh 2 jump', async () => {
    const onJumpToShot = vi.fn();
    const showModalSpy = vi.spyOn(HTMLDialogElement.prototype, 'showModal');
    const closeSpy = vi.spyOn(HTMLDialogElement.prototype, 'close');
    const user = userEvent.setup();

    const runWithCompare = makeRunDetail({
      forensics_comparison: sampleComparisonReport,
    });

    const { container } = render(
      <Step4AuditExport
        run={runWithCompare}
        exporting={false}
        exportResult={null}
        onExport={vi.fn()}
        onJumpToShot={onJumpToShot}
      />,
    );

    const compareBtn = screen.getByRole('button', { name: /Đối chiếu với video mẫu/i });
    expect(within(compareBtn).getByText(/92%/)).toBeInTheDocument();

    await user.click(compareBtn);
    expect(showModalSpy).toHaveBeenCalledTimes(1);

    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    expect(dialog).toHaveAttribute('closedby', 'any');
    expect(dialog).not.toHaveAttribute('role');
    expect(dialog).not.toHaveAttribute('aria-modal');

    const scope = within(dialog!);
    expect(scope.getByText(/92%/)).toBeInTheDocument();
    expect(scope.getByText(/Nhịp cắt/i)).toBeInTheDocument();
    expect(scope.getByText(/Chuyển động máy/i)).toBeInTheDocument();
    expect(scope.getByText(/Âm thanh/i)).toBeInTheDocument();
    expect(scope.getByText(/Clip đứng hình/i)).toBeInTheDocument();
    expect(scope.getByText(/Cảnh có thoại bị câm/i)).toBeInTheDocument();

    await user.click(scope.getByRole('button', { name: /Sửa Cảnh 2/i }));
    expect(onJumpToShot).toHaveBeenCalledWith(1);
    expect(closeSpy).toHaveBeenCalled();
  });

  it('replaces optional rea-video card with built-in Pure Rust forensics-rs card in ConnectionsView', () => {
    render(
      <ConnectionsView
        preflight={{ ...mockPreflight, forensics_engine: { installed: true, mode: 'native-rust' } }}
        settings={mockSettings}
        refreshing={false}
        onRefreshPreflight={vi.fn()}
        onSettingsUpdated={vi.fn()}
      />,
    );

    expect(screen.getByText('forensics-rs')).toBeInTheDocument();
    expect(screen.getByText(/Tích hợp sẵn Pure Rust/i)).toBeInTheDocument();
    expect(screen.getByText(/Không cần cài Python hay rea-video/i)).toBeInTheDocument();
    expect(screen.queryByText(/^rea-video$/i)).not.toBeInTheDocument();
  });

  it('renders tinyasr model status card, triggers 1-click model install, and saves asr_mode in ConnectionsView', async () => {
    let installBody: Record<string, unknown> | null = null;
    let savedPatch: Record<string, unknown> | null = null;
    let viInstalled = false;

    const makeTinyAsrPreflight = (hasVi: boolean): PreflightResult => ({
      ...mockPreflight,
      tinyasr: {
        enabled: true,
        mode: 'parallel',
        models_dir: '/Users/dev/Library/Application Support/VideoLab Studio/models/tinyasr',
        core_ready: hasVi,
        installed_languages: hasVi ? ['vi'] : [],
        available_languages: [
          { code: 'vi', label: 'Tiếng Việt', installed: hasVi, size_mb: 35.1 },
          { code: 'en', label: 'Tiếng Anh', installed: false, size_mb: 33.4 },
          { code: 'zh', label: 'Tiếng Trung', installed: false, size_mb: 37.2 },
        ],
      },
    });

    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url, init) => {
        if (url === '/api/preflight/install-asr-models' && init?.method === 'POST') {
          installBody = JSON.parse(String(init.body));
          viInstalled = true;
          return new Response(
            JSON.stringify({
              ...makeTinyAsrPreflight(true),
              installed_asr_models: ['silero_vad', 'tinylid', 'vi'],
            }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        if (url === '/api/settings' && init?.method === 'PUT') {
          savedPatch = JSON.parse(String(init.body));
          return new Response(
            JSON.stringify({ ...mockSettings, ...savedPatch }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        if (url.startsWith('/api/preflight')) {
          return new Response(JSON.stringify(makeTinyAsrPreflight(viInstalled)), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          });
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    await user.click(within(nav).getByRole('button', { name: /Kết nối & Tín dụng/i }));

    const tinyasrTitle = await screen.findByText('tinyasr');
    const tinyasrCard = tinyasrTitle.closest('.check-card') as HTMLElement;
    expect(tinyasrCard).not.toBeNull();
    const cardScope = within(tinyasrCard);
    const pillsScope = within(cardScope.getByLabelText(/Gói ngôn ngữ tinyasr/i));
    expect(pillsScope.getByText('VI')).toBeInTheDocument();
    expect(pillsScope.getByText('EN')).toBeInTheDocument();
    expect(pillsScope.getByText('ZH')).toBeInTheDocument();

    const installViBtn = cardScope.getByRole('button', { name: /Tải gói VI \(~41 MB\)/i });
    await user.click(installViBtn);

    await waitFor(() => {
      expect(installBody).toEqual({ languages: ['vi'] });
    });
    expect(await pillsScope.findByText(/VI ✓/i)).toBeInTheDocument();
    expect(cardScope.queryByRole('button', { name: /Tải gói VI \(~41 MB\)/i })).not.toBeInTheDocument();

    const asrModeSelect = screen.getByLabelText(/Phân tích lời thoại \(tinyasr\)/i);
    await user.selectOptions(asrModeSelect, 'fast_offload');
    await user.click(screen.getByRole('button', { name: /Lưu cài đặt/i }));

    await waitFor(() => {
      expect(savedPatch).not.toBeNull();
    });
    expect(savedPatch).toMatchObject({ asr_mode: 'fast_offload' });
  });

  it('displays early detected language and opens ForensicsDetailDialog with tinyasr transcript segments and copy button', async () => {
    vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(function (this: HTMLDialogElement) {
      this.setAttribute('open', '');
    });
    vi.spyOn(HTMLDialogElement.prototype, 'close').mockImplementation(function (this: HTMLDialogElement) {
      this.removeAttribute('open');
      this.dispatchEvent(new Event('close'));
    });

    const user = userEvent.setup();
    const writeTextSpy = vi.spyOn(navigator.clipboard, 'writeText').mockResolvedValue(undefined);

    const transcriptReport: VideoForensicsReport = {
      ...sampleForensicsReport,
      audio: {
        ...sampleForensicsReport.audio!,
        transcript: {
          engine: 'tinyasr',
          status: 'ok',
          detected_language: 'vi',
          language_confidence: 0.94,
          full_text: 'Serum Vitamin C giúp da sáng mịn. Dùng mỗi sáng nhé.',
          segments: [
            { start_sec: 0.0, end_sec: 2.5, text: 'Serum Vitamin C giúp da sáng mịn.' },
            { start_sec: 2.6, end_sec: 4.8, text: 'Dùng mỗi sáng nhé.' },
          ],
          word_count: 11,
          words_per_sec: 2.4,
          asr_ms: 320,
          note_vi: null,
        },
      },
      shots: [
        {
          ...sampleForensicsReport.shots[0],
          spoken_text: 'Serum Vitamin C giúp da sáng mịn.',
        },
        sampleForensicsReport.shots[1],
      ],
    };

    const runWithTranscript = makeRunDetail({
      active: false,
      source_language: '',
      source_forensics: transcriptReport,
    });

    const { rerender, container } = render(
      <Step2Learn run={runWithTranscript} onGoToStep3={vi.fn()} onOpenLibrary={vi.fn()} />,
    );

    expect(screen.getByText(/·\s*VI\b/)).toBeInTheDocument();
    const openBtn = screen.getByRole('button', { name: /Xem mổ xẻ & lời thoại/i });
    await user.click(openBtn);

    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    const scope = within(dialog!);
    expect(scope.getByText(/Lời thoại bóc tách \(tinyasr\)/i)).toBeInTheDocument();
    expect(scope.getByText(/\[0\.0–2\.5s\]/)).toBeInTheDocument();
    expect(scope.getAllByText(/Serum Vitamin C giúp da sáng mịn\./i).length).toBeGreaterThanOrEqual(2);
    expect(scope.getByText(/94%/)).toBeInTheDocument();

    const copyBtn = scope.getByRole('button', { name: /Sao chép/i });
    await user.click(copyBtn);
    expect(writeTextSpy).toHaveBeenCalledWith('Serum Vitamin C giúp da sáng mịn. Dùng mỗi sáng nhé.');
    expect(await scope.findByText(/Đã sao chép/i)).toBeInTheDocument();

    // Also verify muted guidance renders when model_not_installed
    const missingModelReport: VideoForensicsReport = {
      ...sampleForensicsReport,
      audio: {
        ...sampleForensicsReport.audio!,
        transcript: {
          engine: 'tinyasr',
          status: 'model_not_installed',
          detected_language: null,
          language_confidence: null,
          full_text: '',
          segments: [],
          word_count: 0,
          words_per_sec: null,
          asr_ms: 0,
          note_vi: 'Chưa tải gói phân tích lời thoại cục bộ (tinyasr). Vào mục Kết nối & Tín dụng để tải mô hình.',
        },
      },
    };
    rerender(
      <Step2Learn
        run={makeRunDetail({ active: false, source_language: '', source_forensics: missingModelReport })}
        onGoToStep3={vi.fn()}
        onOpenLibrary={vi.fn()}
      />,
    );
    expect(
      scope.getByText(/Chưa tải gói phân tích lời thoại cục bộ \(tinyasr\)/i),
    ).toBeInTheDocument();
  });

  it('renders output spoken transcript, policy warnings, and speech anomalies in RemakeCompareDialog', async () => {
    vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(function (this: HTMLDialogElement) {
      this.setAttribute('open', '');
    });
    vi.spyOn(HTMLDialogElement.prototype, 'close').mockImplementation(function (this: HTMLDialogElement) {
      this.removeAttribute('open');
      this.dispatchEvent(new Event('close'));
    });

    const user = userEvent.setup();
    const comparisonWithSpeech: RemakeComparisonReport = {
      ...sampleComparisonReport,
      output_transcript: {
        status: 'ok',
        detected_language: 'en',
        language_confidence: 0.91,
        full_text: 'This serum cures acne permanently.',
        script_coverage_ratio: 0.42,
        policy_warnings_vi: ['Từ cấm: trị dứt điểm'],
        note_vi: null,
      },
      shot_rows: [
        {
          ...sampleComparisonReport.shot_rows[0],
          spoken_text: 'This serum cures acne',
          spoken_match_ratio: 0.42,
        },
        sampleComparisonReport.shot_rows[1],
      ],
      anomalies: [
        {
          code: 'speech_language_mismatch',
          shot_index: null,
          severity: 'warn',
          message_vi: "Phát hiện lời thoại bằng ngôn ngữ 'en' (độ tin cậy 91%) thay vì tiếng Việt.",
        },
        {
          code: 'script_drift',
          shot_index: 0,
          severity: 'warn',
          message_vi: 'Cảnh 1 có lời thoại thực tế lệch nhiều so với kịch bản dự kiến.',
        },
      ],
    };

    const { container } = render(
      <Step4AuditExport
        run={makeRunDetail({ forensics_comparison: comparisonWithSpeech })}
        exporting={false}
        exportResult={null}
        onExport={vi.fn()}
        onJumpToShot={vi.fn()}
      />,
    );

    await user.click(screen.getByRole('button', { name: /Đối chiếu với video mẫu/i }));
    const dialog = container.querySelector('dialog');
    expect(dialog).not.toBeNull();
    const scope = within(dialog!);

    expect(scope.getByText(/Lời thoại thực tế trong thành phẩm \(tinyasr\)/i)).toBeInTheDocument();
    expect(scope.getByText(/Lệch ngôn ngữ thoại/i)).toBeInTheDocument();
    expect(scope.getByText(/Lệch lời thoại dự kiến/i)).toBeInTheDocument();
    expect(scope.getAllByText(/42%/).length).toBeGreaterThanOrEqual(1);
    expect(scope.getByText(/Từ cấm: trị dứt điểm/i)).toBeInTheDocument();
    expect(scope.getByText(/This serum cures acne permanently\./i)).toBeInTheDocument();
  });

  it('updates tinyasr disabled label immediately after saving asr_mode off and back without preflight refresh', async () => {
    let preflightCalls = 0;
    const basePreflight: PreflightResult = {
      ...mockPreflight,
      tinyasr: {
        enabled: true,
        mode: 'parallel',
        models_dir: '/models/tinyasr',
        core_ready: true,
        installed_languages: ['vi'],
        available_languages: [
          { code: 'vi', label: 'Tiếng Việt', installed: true, size_mb: 35.1 },
          { code: 'en', label: 'Tiếng Anh', installed: false, size_mb: 33.4 },
          { code: 'zh', label: 'Tiếng Trung', installed: false, size_mb: 37.2 },
        ],
      },
    };

    vi.stubGlobal(
      'fetch',
      mockFetchImplementation((url, init) => {
        if (url === '/api/settings' && init?.method === 'PUT') {
          const patch = JSON.parse(String(init.body));
          return new Response(
            JSON.stringify({ ...mockSettings, ...patch }),
            { status: 200, headers: { 'Content-Type': 'application/json' } },
          );
        }
        if (url.startsWith('/api/preflight')) {
          preflightCalls += 1;
          return new Response(JSON.stringify(basePreflight), {
            status: 200,
            headers: { 'Content-Type': 'application/json' },
          });
        }
        return null;
      }),
    );

    const user = userEvent.setup();
    render(<App />);

    const nav = screen.getByRole('navigation', { name: /danh mục chức năng/i });
    await user.click(within(nav).getByRole('button', { name: /Kết nối & Tín dụng/i }));

    const tinyasrCard = (await screen.findByText('tinyasr')).closest('.check-card') as HTMLElement;
    const cardScope = within(tinyasrCard);
    expect(cardScope.queryByText(/Đang tắt/i)).not.toBeInTheDocument();
    const callsBeforeSave = preflightCalls;

    const asrModeSelect = screen.getByLabelText(/Phân tích lời thoại \(tinyasr\)/i);
    await user.selectOptions(asrModeSelect, 'off');
    await user.click(screen.getByRole('button', { name: /Lưu cài đặt/i }));

    expect(await cardScope.findByText(/Đang tắt/i)).toBeInTheDocument();
    expect(preflightCalls).toBe(callsBeforeSave);

    await user.selectOptions(asrModeSelect, 'parallel');
    await user.click(screen.getByRole('button', { name: /Lưu cài đặt/i }));

    await waitFor(() => {
      expect(cardScope.queryByText(/Đang tắt/i)).not.toBeInTheDocument();
    });
    expect(preflightCalls).toBe(callsBeforeSave);
  });

  it('ignores pending clipboard writeText resolution after switching report or unmounting ForensicsDetailDialog', async () => {
    vi.spyOn(HTMLDialogElement.prototype, 'showModal').mockImplementation(function (this: HTMLDialogElement) {
      this.setAttribute('open', '');
    });
    vi.spyOn(HTMLDialogElement.prototype, 'close').mockImplementation(function (this: HTMLDialogElement) {
      this.removeAttribute('open');
      this.dispatchEvent(new Event('close'));
    });

    const user = userEvent.setup();
    let resolveFirst!: () => void;
    let resolveSecond!: () => void;
    const writeTextSpy = vi
      .spyOn(navigator.clipboard, 'writeText')
      .mockImplementationOnce(() => new Promise<void>((res) => { resolveFirst = res; }))
      .mockImplementationOnce(() => new Promise<void>((res) => { resolveSecond = res; }));

    const setTimeoutSpy = vi.spyOn(window, 'setTimeout');

    const makeReportWithText = (text: string): VideoForensicsReport => ({
      ...sampleForensicsReport,
      audio: {
        ...sampleForensicsReport.audio!,
        transcript: {
          engine: 'tinyasr',
          status: 'ok',
          detected_language: 'vi',
          language_confidence: 0.95,
          full_text: text,
          segments: [{ start_sec: 0, end_sec: 2.0, text }],
          word_count: 4,
          words_per_sec: 2.0,
          asr_ms: 200,
          note_vi: null,
        },
      },
    });

    const report1 = makeReportWithText('Lời thoại video thứ nhất.');
    const report2 = makeReportWithText('Lời thoại video thứ hai.');

    const { rerender, unmount, container } = render(
      <ForensicsDetailDialog report={report1} title="Mổ xẻ 1" onClose={vi.fn()} />,
    );

    const dialog = container.querySelector('dialog')!;
    const scope = within(dialog);
    await user.click(scope.getByRole('button', { name: /Sao chép/i }));
    expect(writeTextSpy).toHaveBeenCalledTimes(1);

    // Switch report while first clipboard write is still pending
    rerender(<ForensicsDetailDialog report={report2} title="Mổ xẻ 2" onClose={vi.fn()} />);
    resolveFirst();
    await Promise.resolve();
    await Promise.resolve();

    expect(scope.queryByText(/Đã sao chép/i)).not.toBeInTheDocument();
    expect(setTimeoutSpy.mock.calls.filter(([, ms]) => ms === 2200)).toHaveLength(0);

    // Click copy on report2 and unmount while second write is still pending
    await user.click(scope.getByRole('button', { name: /Sao chép/i }));
    expect(writeTextSpy).toHaveBeenCalledTimes(2);
    unmount();
    resolveSecond();
    await Promise.resolve();
    await Promise.resolve();

    expect(setTimeoutSpy.mock.calls.filter(([, ms]) => ms === 2200)).toHaveLength(0);
  });
});

