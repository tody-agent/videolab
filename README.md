# VideoLab — TikTok Affiliate Video Studio

**VideoLab Studio** là ứng dụng web chạy cục bộ (mã nguồn mở 100%) giúp sản xuất video **TikTok Affiliate dọc `9:16` (`1080×1920`)** từ **1 đường dẫn video TikTok mẫu** — không cần thuê bao G-Labs Studio MAX hay khóa API trả phí bên thứ ba.

## Điểm nổi bật

- **Nhập 1 link — Xuất thẳng 1 video `.mp4` hoàn chỉnh:** Dán link TikTok (hoặc tải file `.mp4` dự phòng), chọn tùy chọn nhân vật (`Tự động tay cầm/POV`, `Tự sinh gương mặt AI mới`, hoặc nhân vật trong `Kho Nhân Vật`), đính kèm 1–4 ảnh sản phẩm riêng nếu muốn.
- **Vừa học vừa làm (Dual-Track song song):**
  - **Luồng A (`learner`):** Tự phân tích nhịp cắt, hook mở đầu và lý do video gốc hiệu quả (`rea-video` nếu có, mặc định fallback `ffmpeg scdet` + contact sheet qua `agy CLI`), hiển thị trực tiếp 4 thẻ bài học tiếng Việt ở Bước 2 và tự lưu vào **Kho Xu Hướng**.
  - **Luồng B (`khóa sản phẩm & dựng video`):** Khóa chặt hình dáng, màu sắc, chữ trên nhãn và tỷ lệ so với bàn tay (`ProductLockSpec`), tạo frame **Nano Banana 3** qua `gflow-cli` (`--ref` file cục bộ), lồng giọng đọc tiếng Việt bằng `edge-tts`, dựng clip `omni-1.2` / `veo-lite`, ghép phụ đề `.ass` vùng an toàn TikTok Shop bằng `ffmpeg`.
- **Kiểm duyệt 2 chặng & tự sửa lỗi (Strict 2-Stage QA):**
  - **Chặng 1 (Pre-Video Frame QA):** Soi từng frame `nano3` so với ảnh sản phẩm gốc (tối đa 2 lượt tự sửa). Nếu vẫn lỗi sẽ **dừng cứng tại Bước 3** để bảo vệ credit video.
  - **Chặng 2 (Final Video & TikTok Shop Policy QA):** Xem & nghe toàn bộ `final.mp4`, định tuyến sửa tự động (thoại vi phạm → TTS, watermark → crop/frame, rung/biến hình → hạ motion). Chặn cứng nút Xuất `.mp4` và `.zip` nếu vi phạm chính sách cứng (`policy_blocked`); cổng xác nhận rõ ràng nếu chỉ còn cảnh báo mềm (`+0 win_score`).
- **Giao diện 1 màn hình cố định chuẩn Apple HIG / Cupertino:** Gói gọn trên khung desktop `100dvh` không cuộn dọc trang, hỗ trợ **Light / Dark mode**, native `<dialog closedby="any">`, và popover `Gần đây` theo dõi job `Đang chạy` / `Gián đoạn`.

## Tải bản cài đặt sẵn (dùng thử ngay — không cần Node.js)

Tải bản mới nhất tại **[GitHub Releases](https://github.com/tody-agent/videolab/releases/latest)**:

| Nền tảng | File tải về | Cách mở |
|---|---|---|
| 🍎 **macOS Universal (M1–M4 & Intel)** | `VideoLab-Studio-v*-macOS-Universal.dmg` | Mở `.dmg`, kéo **VideoLab Studio.app** vào `Applications` |
| 🍎 **macOS Universal App (ZIP)** | `VideoLab-Studio-v*-macOS-Universal-App.zip` | Giải nén để lấy thẳng **VideoLab Studio.app** |
| 🍎 **macOS Portable (.command)** | `VideoLab-Studio-v*-macOS-portable.zip` | Giải nén → mở `Install & Start VideoLab.command` |
| 🪟 **Windows 10/11 (64-bit)** | `VideoLab-Studio-v*-Windows-x64-Setup.exe` | Chạy trình cài đặt 1-click |

> **Lưu ý mở lần đầu trên macOS:** Vì ứng dụng mã nguồn mở chưa ký chứng chỉ Apple Developer, lần đầu hãy chuột phải → **Open** (hoặc chạy `xattr -dr com.apple.quarantine "/Applications/VideoLab Studio.app"`).

## Chạy nhanh từ mã nguồn (Demo Mode — không tốn credit)

Yêu cầu: `python3` (3.12+), `node` (22+), `pnpm`, `ffmpeg` & `ffprobe`.

```bash
chmod +x scripts/setup.sh scripts/start.sh
./scripts/setup.sh
./scripts/start.sh
```

Mở trình duyệt tại `http://127.0.0.1:8420`, chọn **Demo nhanh** ở Bước 1, dán 1 link TikTok mẫu (hoặc bấm **Dán mẫu**) rồi bấm **Tạo video ngay**.

Trên Windows:

```bat
scripts\start.bat
```

## Cài đặt chạy thực tế (`gflow-cli` + `agy CLI`)

Để chạy chế độ **Tự động** tạo ảnh/video thật qua Google Flow và phân tích đa phương thức qua Antigravity:

1. Cài và đăng nhập **`ffroliva/gflow-cli`** (mở Chrome đăng nhập Google Flow một lần):
   ```bash
   uv tool install 'gflow-cli[tts,chain]'
   gflow auth login --browser chrome
   gflow auth status --profile default
   ```
2. Đảm bảo **`agy CLI`** đã cài và đăng nhập tài khoản Antigravity trên máy:
   ```bash
   agy --version
   ```
3. Mở mục **Kết nối & Tín dụng** trong ứng dụng, bấm **Kiểm tra lại** để xác nhận tất cả công cụ (`ffmpeg`, `ffprobe`, `yt-dlp`, `edge-tts`, `gflow-cli`, `agy CLI`) đều ở trạng thái sẵn sàng.

> *(Tùy chọn)* Cài `rea-video` nếu muốn phân tích cảnh nâng cao; nếu chưa cài, VideoLab tự động dùng `ffmpeg scdet`.

## Kiến trúc thư mục

```text
videolab/
├── backend/
│   ├── app.py                  # FastAPI REST + SSE + SPA static mount (127.0.0.1:8420)
│   ├── db.py                   # SQLite (runs, shots, characters, trend_formulas, qa_fix_rules)
│   ├── models.py               # Pydantic schemas
│   ├── policies/               # Quy tắc lọc từ khóa TikTok Shop Việt Nam
│   └── pipeline/               # orchestrator (bao gồm tạo frame/clip qua gflow_runner),
│                               # ingestor, agy_client, gflow_runner, learner, product_lock,
│                               # script_planner, policy_filter, prompt_compiler,
│                               # qa_auditor, voice_tts, assembler
├── frontend/                   # React 18 + TypeScript + Vite (Cupertino Vanilla CSS, 4-step UI)
├── scripts/
│   ├── setup.sh                # Cài Python .venv + pnpm install/build frontend/dist
│   ├── start.sh                # Khởi động server Linux/macOS
│   └── start.bat               # Khởi động server Windows
└── docs/
    ├── superpowers/specs/      # Tài liệu thiết kế kỹ thuật VideoLab Studio
    └── legacy-glabs/           # Lưu trữ tài liệu & ảnh chụp G-Labs Studio đóng mã nguồn cũ
```

## Phát triển & Kiểm thử

```bash
# Kiểm thử backend
.venv/bin/pytest -v

# Kiểm thử frontend
pnpm --dir frontend test --run

# Build production frontend -> frontend/dist/
pnpm --dir frontend build
```

## Lưu ý về G-Labs Studio cũ

Kho mã nguồn này trước đây lưu trữ tài liệu, ảnh chụp màn hình và thông số Webhook/Workflow của phần mềm đóng mã nguồn **G-Labs Studio**. Toàn bộ tài liệu tham khảo cũ đã được lưu trữ gọn gàng tại [`docs/legacy-glabs/`](docs/legacy-glabs/).
