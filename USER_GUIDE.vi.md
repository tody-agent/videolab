# Hướng dẫn Sử dụng & Use Case Thực chiến — G-Labs Studio

Tài liệu này hướng dẫn từng bước cách cài đặt, vận hành **G-Labs Studio** cùng tiện ích **Auth Helper `v9.0.22`**, đồng thời cung cấp **8 kịch bản ứng dụng thực tế (use case)** kèm cấu hình JSON, lệnh API và file Workflow nạp dùng ngay.

> **Tài liệu liên quan:** [README.md](README.md) · [ARCHITECTURE.vi.md](ARCHITECTURE.vi.md) · [WEBHOOK_INTEGRATION.vi.md](WEBHOOK_INTEGRATION.vi.md) · [WORKFLOW_JSON_SPEC.md](WORKFLOW_JSON_SPEC.md) · [System-Prompt_CHARACTER-SHEET-GENERATOR.md](System-Prompt_CHARACTER-SHEET-GENERATOR.md)

---

## Phần 1 — Hướng dẫn bắt đầu nhanh trong 5 phút

```mermaid
flowchart LR
    S1["1. Cài App & Chọn gói"] --> S2["2. Cài Auth Helper v9.0.22"]
    S2 --> S3["3. Kết nối Tài khoản & Proxy"]
    S3 --> S4["4. Tạo Kho Nhân vật (@tag)"]
    S4 --> S5["5. Sản xuất (UI / Workflow / MCP / API)"]
```

### 1.1 Cài đặt G-Labs Studio & phân quyền theo gói

Tải bộ cài đúng hệ điều hành từ [duckspace.net](https://duckspace.net/g-labs-studio/) (xem hướng dẫn chi tiết Windows/macOS ở [README.md](README.md)), mở app và đăng nhập Google để kích hoạt gói:

| Gói | Quyền lợi chính | Phù hợp với |
|---|---|---|
| **BASIC** | Các công cụ tạo ảnh/video cơ bản trên giao diện desktop | Người mới làm quen, tạo lẻ/lô nhỏ |
| **PLUS** | Mở khóa **Google Vids**, **Google Pics**, **Workflow (đồ thị node)**, **Prompt Writer** và **Auto-fix prompt** bằng LLM, Dreamina, Meta Muse | Nhà sáng tạo nội dung, làm phim ngắn, TMĐT |
| **MAX** | Toàn bộ tính năng PLUS + **MCP Server & REST/OpenAI API (`127.0.0.1:8765`)** + chạy đa luồng tối đa mỗi tài khoản (5 việc/tài khoản, Grok 4 việc/tài khoản) | Studio, agency, tích hợp n8n / Make / AI Agent |
| **TEAM** | Đăng nhập và chạy đồng thời trên nhiều máy tính (giá theo số thiết bị) | Đội ngũ sản xuất nhiều thành viên |

> Mỗi tài khoản thông thường chỉ hoạt động trên **1 máy tại một thời điểm** — đăng nhập ở máy mới sẽ đăng xuất máy trước đó.

### 1.2 Cài đặt & sử dụng tiện ích Chrome `Auth Helper` (`v9.0.22`)

Tiện ích [G-Labs_Studio_Auth_Helper.zip](G-Labs_Studio_Auth_Helper.zip) cần thiết khi bạn muốn dùng **Grok ở chế độ Extension** hoặc hỗ trợ xác thực phiên **Google Flow**.

1. Giải nén [G-Labs_Studio_Auth_Helper.zip](G-Labs_Studio_Auth_Helper.zip) ra một thư mục cố định trên máy (không xóa sau khi cài).
2. Mở Chrome → truy cập `chrome://extensions` → bật **Developer mode (Chế độ dành cho nhà phát triển)** ở góc trên bên phải.
3. Bấm **Load unpacked (Tải tiện ích đã giải nén)** → chọn thư mục vừa giải nén.
4. Mở sẵn và đăng nhập `https://flow.google.com` và/hoặc `https://grok.com` trong cùng hồ sơ Chrome đó.
5. Bấm biểu tượng **G-Labs Studio - Auth Helper** (hoặc nút nổi trên trang Flow) để kiểm tra 3 đèn trạng thái:
   - **App Bridge (`🔗`):** Xanh khi kết nối được tới G-Labs Studio (`127.0.0.1:18923`).
   - **Labs Session (`🌐`):** Xanh khi có tab Flow/Labs hợp lệ đang mở.
   - **Verification (`🛡️`):** Xanh khi sẵn sàng xác thực.
   - **3 nút thao tác:** `🔍 Check` (kiểm tra lại trạng thái), `⚡ Verify` (chạy thử lấy mã xác thực), `🔄 Refresh` (chỉ xóa cookie của riêng domain canvas như `flow.google.com`/`labs.google` và tải lại tab — bản `v9.0.22` **không** làm đăng xuất tài khoản Google chính của bạn trên `.google.com`).

### 1.3 Kết nối Tài khoản AI & các thiết lập an toàn khuyên dùng

Vào **Cài Đặt (Settings)** để thêm tài khoản cho các trang bạn sử dụng:

- **Tài khoản Flow** → dùng cho **Flow Ảnh** và **Flow Video**.
- **Tài khoản Google** → dùng chung cho **Google Vids** (bật ô *Video*) và **Google Pics** (bật ô *Ảnh*). Hết giây Vids thì app chỉ tắt ô *Video*, ảnh Pics vẫn chạy bình thường.
- **Tài khoản ChatGPT** → dùng cho **GPT Image**.
- **Tài khoản Vibes** / **Tài khoản Muse** / **Tài khoản Dreamina** → dùng cho Meta Vibes, Meta Muse, Dreamina (CapCut).
- **Tài khoản Grok** → mặc định dùng kho tài khoản Grok, hoặc chuyển sang chế độ **Extension** chạy qua tab `grok.com` đã đăng nhập.

**4 thiết lập nên bật ngay từ đầu để tránh khóa tài khoản / mất công chạy lại:**

1. **Kho proxy:** Mỗi tài khoản nên gắn 1 proxy cố định riêng biệt (1 tài khoản Google dùng chung 1 proxy cho cả Flow, Vids, Pics).
2. **Độ trễ giữa các yêu cầu (tab MCP & REST API):** Khi chạy lô lớn hoặc gặp lỗi `USER_REQUESTS_THROTTLED` / `429`, tăng từ *Ngay lập tức (2–3s)* lên `5-10s` hoặc `10-20s`.
3. **Tự động sửa prompt bị chặn (*Settings → LLM Assistant*):** Nhờ LLM viết lại tối đa 2 lần khi prompt dính kiểm duyệt (tên người nổi tiếng, từ nhạy cảm).
4. **Tự động xoá logo:** Tắt nút **Hiển thị logo Veo / Gemini** (hoặc **Hiển thị logo Meta AI**) để app tự khôi phục điểm ảnh dưới logo ngay khi tải về.

### 1.4 Bốn chế độ vận hành — Chọn cách nào cho đúng?

| Chế độ | Khi nào nên dùng | Cách bắt đầu nhanh |
|---|---|---|
| **1. Bảng Hàng đợi UI (Batch Queue)** | Chạy danh sách 10–500 prompt nhanh, kéo-thả ảnh tham chiếu tự khớp theo tên file | Chọn trang (Flow Ảnh/Video, Pics, Vids…) → dán prompt (mỗi dòng 1 prompt) hoặc nhập `.txt`/Excel → bấm **Run** (có thể thêm thẻ `[4s]`, `[8s]` ngay trong từng dòng video) |
| **2. Kho Nhân vật (`@tên`)** | Làm phim ngắn, series truyện tranh, KOL ảo cần giữ mặt/trang phục/giọng xuyên suốt nhiều cảnh | Dùng prompt trong [System-Prompt_CHARACTER-SHEET-GENERATOR.md](System-Prompt_CHARACTER-SHEET-GENERATOR.md) tạo ảnh 3 góc nhìn nền trắng → lưu vào **Nhân vật** (gắn ảnh + giọng Flow + ghi chú) → gọi `@tên` trong prompt |
| **3. Đồ thị Node Workflow (`.json`)** | Dây chuyền nhiều bước lặp lại (ý tưởng → LLM viết prompt → ảnh → video → tách frame cuối → video tiếp → ghép FFmpeg) | Mở trang **Workflow** → chuột phải vào socket để nối dây tự động, hoặc bấm **Open Flow** nạp file `.json` → **Run Flow** |
| **4. MCP & REST / OpenAI API (`127.0.0.1:8765`)** | Tự động hóa không chạm tay qua Claude Code, Cursor, Codex, Antigravity, n8n, Make, Python, PowerShell | Gói **MAX** → trang **MCP & REST API** → **Khởi động Server** → chép API key hoặc câu prompt cài MCP 1 dòng |

---

## Phần 2 — 8 Use Case thực chiến (kèm cấu hình chạy ngay)

> **Lưu ý:** Toàn bộ ví dụ JSON dưới đây đều hợp lệ tuyệt đối (dùng đường dẫn file cục bộ `{"path": "..."}` khi client chạy cùng máy với G-Labs Studio; nếu gọi từ máy khác, thay bằng chuỗi `"data:image/png;base64,..."`). Luôn dùng các ID model đang hoạt động (`nano_banana_3`, `nano_banana_2`, `veo_31_lite`, `omni_flash_12`).

---

### Use Case 1: Sản xuất phim ngắn / hoạt hình đồng nhất nhân vật & giọng nói

- **Bài toán thực tế:** Bạn muốn làm tập phim 10–20 cảnh có hai nhân vật `@leo` và `@luna` giữ nguyên khuôn mặt, quần áo và giọng nói qua mọi góc máy.
- **Công cụ & Model đề xuất:** [System-Prompt_CHARACTER-SHEET-GENERATOR.md](System-Prompt_CHARACTER-SHEET-GENERATOR.md) + **Flow Ảnh (`nano_banana_3`)** + **Kho Nhân vật** + **Flow Video (`veo_31_lite` hoặc `omni_flash_12` mode `components`)**.

```mermaid
flowchart LR
    SP["System Prompt Character Sheet"] --> NB["Nano Banana 3 (Tạo ảnh 3 góc nền trắng)"]
    NB --> CHAR["Lưu Kho Nhân vật (@leo, @luna + giọng Flow)"]
    CHAR --> PRE["Pre-upload ảnh lên tài khoản Flow"]
    PRE --> VID["Veo 3.1 Lite / Omni Flash 1.2 (components)"]
```

- **Quy trình thực hiện:**
  1. Dán nội dung trong [System-Prompt_CHARACTER-SHEET-GENERATOR.md](System-Prompt_CHARACTER-SHEET-GENERATOR.md) vào chatbot bất kỳ, yêu cầu: `"2 characters named @leo @luna, cozy 3D fantasy theme, Pixar style"`.
  2. Chạy prompt Character Sheet đó trên **Flow Ảnh** (`nano_banana_3`) để có ảnh 3 góc nhìn (trước / ngang / sau) trên nền trắng.
  3. Đăng ký nhân vật vào kho qua giao diện **Nhân vật** hoặc gọi `POST /api/characters`:

```json
{
  "name": "Luna",
  "image": {
    "path": "D:/studio/characters/luna_sheet.png"
  },
  "voice_preset_id": "kore",
  "personality_notes": "Nữ thám hiểm trẻ, áo khoác xanh đậm, tóc nâu buộc cao, giọng ấm và tò mò"
}
```

  4. Upload trước toàn bộ ảnh nhân vật lên các tài khoản Flow để những lần render sau (nhất là qua proxy) chạy tức thì:

```json
{
  "names": ["Luna", "Leo"],
  "providers": ["flow"]
}
```
*(Gửi tới `POST /api/characters/preupload`)*

  5. Sinh cảnh video gọi trực tiếp `@Luna` và `@Leo` qua `POST /api/video/generate`:

```json
{
  "prompt": "@Luna và @Leo bước qua cây cầu gỗ trong khu rừng sương mù lúc bình minh, máy quay dolly chậm theo sau",
  "model": "veo_31_lite",
  "mode": "components",
  "aspect_ratio": "16:9",
  "resolution": ["720p", "1080p"],
  "video_length": 8,
  "use_characters": true,
  "voice": "kore",
  "remove_logo": true
}
```

- **Mẹo tối ưu:** Với `veo_31_lite` mode `components`, độ dài cố định tối ưu là `8` giây; muốn tạo clip linh hoạt `3–15` giây hoặc ghép tới 10 ảnh thành phần, đổi sang `omni_flash_12`.

---

### Use Case 2: Chụp ảnh sản phẩm TMĐT & Lookbook hàng loạt (4K / 8K + Upscale GPU miễn phí)

- **Bài toán thực tế:** Shop thời trang / mỹ phẩm có 50 ảnh sản phẩm chụp thô trên bàn, cần tạo bộ ảnh quảng cáo chuyên nghiệp (nhiều bối cảnh: bãi biển, studio tối giản, ánh nắng chiều) ở độ phân giải in ấn `4K`/`8K`.
- **Công cụ & Model đề xuất:** **Flow Ảnh (`nano_banana_3`)** (có tạo gốc 2K, upscale `4K`/`8K` trên ULTRA) kết hợp **Image Upscaler (`Real-ESRGAN` cục bộ)** khi muốn phóng nét miễn phí không tốn quota.
- **Quy trình thực hiện:**
  - **Trên giao diện UI:** Gom 50 ảnh vào một thư mục → mở **Flow Ảnh** → dán danh sách prompt bối cảnh (dùng `batch_loader` trong Workflow nếu muốn tự chạy lặp cả thư mục) → chọn `Nano Banana 3`, `res_group: "2K"` hoặc `"4K"` → bấm **Run**.
  - **Qua API (`POST /api/image/generate`)** giữ cả ảnh gốc 1K lẫn bản 4K:

```json
{
  "prompt": "đặt chai @serum lên phiến đá cẩm thạch ướt sương giữa ánh nắng sớm, lá xanh mờ phía sau, ảnh quảng cáo thương mại",
  "model": "nano_banana_3",
  "aspect_ratio": "4:5",
  "thinking_level": "high",
  "reference_images": [
    {
      "path": "D:/shop/raw/serum.png"
    }
  ],
  "upscale": ["4K"],
  "keep_original": true,
  "count": 2,
  "remove_logo": true
}
```

  - **Tăng nét 4x miễn phí bằng GPU máy tính (`POST /api/upscale/generate`)** (không cần tài khoản AI, chạy tuần tự từng ảnh):

```json
{
  "image_path": "D:/shop/raw/serum_banner.png",
  "model": "upscayl-standard-4x",
  "scale": 4,
  "format": "webp"
}
```

- **Mẹo tối ưu:** Luôn truyền `{"path": "..."}` (hoặc `image_path`) khi chạy cùng máy để tránh giới hạn payload 50 MB của base64 và bỏ qua khâu mã hóa ảnh.

---

### Use Case 3: Dây chuyền Video dài nối cảnh mượt mà (Workflow JSON + FFmpeg cục bộ)

- **Bài toán thực tế:** Mỗi clip AI chỉ dài 6–10 giây. Bạn muốn tạo video kể chuyện dài liền mạch bằng cách tự động **tách khung hình cuối của Clip 1 làm khung hình đầu cho Clip 2**, sau đó **ghép 2 clip có hiệu ứng mờ dần (`fade`)** ngay trên máy bằng FFmpeg mà không cần mở phần mềm dựng phim.
- **Công cụ & Model đề xuất:** Trang **Workflow** với `prompt` → `video_generate` → `frame_extract` → `video_generate` → `render`.
- **File Workflow `.json` hoàn chỉnh (lưu thành `continuous_video.json` rồi bấm *Open Flow* trong app):**

```json
{
  "nodes": [
    {
      "id": 1,
      "type": "prompt",
      "title": "Cảnh 1",
      "x": -480,
      "y": -140,
      "w": 380,
      "h": 240,
      "inputs": [],
      "outputs": ["Prompt"],
      "values": {
        "prompt": "máy quay lướt chậm qua con phố Tokyo đầy đèn neon dưới mưa nhẹ ban đêm, cinematic 35mm"
      }
    },
    {
      "id": 2,
      "type": "prompt",
      "title": "Cảnh 2 (Nối tiếp)",
      "x": 20,
      "y": 240,
      "w": 380,
      "h": 240,
      "inputs": [],
      "outputs": ["Prompt"],
      "values": {
        "prompt": "tiếp tục góc máy tiến vào một quán ramen nhỏ ấm áp bên đường, khói bốc nghi ngút qua cửa kính"
      }
    },
    {
      "id": 3,
      "type": "video_generate",
      "title": "Clip 1",
      "x": -40,
      "y": -140,
      "w": 400,
      "h": 340,
      "inputs": ["Prompt"],
      "outputs": ["Video"],
      "values": {
        "mode": "text",
        "model": "omni_flash_12",
        "ratio": "VIDEO_ASPECT_RATIO_LANDSCAPE",
        "resolution": "720p",
        "duration": 6
      }
    },
    {
      "id": 4,
      "type": "frame_extract",
      "title": "Tách frame cuối Clip 1",
      "x": 420,
      "y": 40,
      "w": 320,
      "h": 110,
      "inputs": ["Video"],
      "outputs": ["Image"],
      "values": {}
    },
    {
      "id": 5,
      "type": "video_generate",
      "title": "Clip 2 (Từ frame cuối)",
      "x": 800,
      "y": 40,
      "w": 400,
      "h": 360,
      "inputs": ["Prompt", "Start Image", "End Image (optional)"],
      "outputs": ["Video"],
      "values": {
        "mode": "image",
        "model": "omni_flash_12",
        "ratio": "VIDEO_ASPECT_RATIO_LANDSCAPE",
        "resolution": "720p",
        "duration": 6
      }
    },
    {
      "id": 6,
      "type": "render",
      "title": "Ghép Video (FFmpeg)",
      "x": 1260,
      "y": -100,
      "w": 380,
      "h": 280,
      "inputs": ["Video A", "Video B"],
      "outputs": ["Video"],
      "values": {
        "trim_a_head": "0",
        "trim_a_tail": "0",
        "trim_b_head": "0",
        "trim_b_tail": "0",
        "transition": "fade",
        "xfade_dur": "0.5"
      }
    }
  ],
  "edges": [
    { "start_node": 0, "start_socket": 0, "end_node": 2, "end_socket": 0 },
    { "start_node": 2, "start_socket": 0, "end_node": 3, "end_socket": 0 },
    { "start_node": 1, "start_socket": 0, "end_node": 4, "end_socket": 0 },
    { "start_node": 3, "start_socket": 0, "end_node": 4, "end_socket": 1 },
    { "start_node": 2, "start_socket": 0, "end_node": 5, "end_socket": 0 },
    { "start_node": 4, "start_socket": 0, "end_node": 5, "end_socket": 1 }
  ],
  "groups": []
}
```

- **Mẹo tối ưu:** Trong `edges`, `start_node` và `end_node` là **chỉ số 0-based** trong mảng `nodes` (không phải trường `id`). Nếu muốn cắt bỏ 0.3 giây đầu bị khựng của Clip 2, đặt `"trim_b_head": "0.3"` ở node `render`.

---

### Use Case 4: Xây kênh TikTok / Reels / Shorts tự động từ phụ đề `.srt` (Faceless Video)

- **Bài toán thực tế:** Bạn đã có file lồng tiếng (`.mp3`/`.wav`) và phụ đề (`.srt`) cho video kể chuyện/kiến thức 60 giây. Bạn cần sinh nhanh 15–20 ảnh minh họa dọc `9:16` không dính watermark rồi ghép thành video khớp từng dòng phụ đề.
- **Công cụ & Model đề xuất:** **Google Pics (`nano_pics`)** hoặc **Flow Ảnh (`nano_banana_2`)** + **Công cụ Video → Tạo slide ảnh khớp file phụ đề**.
- **Quy trình thực hiện:**
  1. Dán 15–20 mô tả cảnh vào **Google Pics** (hoặc gửi API bên dưới) chọn tỉ lệ `9:16`, `keep: 1`, tắt công tắc **Hiển thị logo Gemini** để app tự gỡ dấu ✦ bằng thuật toán đảo ngược phép phủ (giữ nguyên độ nét ảnh gốc).
  2. Sang **Công cụ Video → Tạo slide ảnh khớp file phụ đề** → nạp thư mục ảnh vừa tạo + tệp `.srt` + file âm thanh.
  3. Bật hiệu ứng chuyển động (Ken Burns / pan-zoom), chọn font/màu phụ đề → xuất video hoàn chỉnh.
  4. *(Tùy chọn)* Dùng tab **Chia video thành nhiều đoạn** để cắt bản dài 5 phút thành 5 clip Shorts 60 giây.

```json
{
  "prompt": "cô gái trẻ ngồi làm việc bên cửa sổ nhìn ra phố mưa, ánh đèn bàn vàng ấm, phong cách minh họa truyện tranh hiện đại",
  "model": "nano_pics",
  "mode": "text_to_image",
  "aspect_ratio": "9:16",
  "keep": 1,
  "remove_logo": true
}
```
*(Gửi tới `POST /api/image/generate` — mỗi lượt Pics trả 3–9 ảnh nhưng chỉ tốn 1 lượt quota dù giữ nhiều ảnh; muốn chọn phương án đẹp nhất hãy đổi `"keep": 0` để giữ toàn bộ).*

---

### Use Case 5: Biến đổi phong cách Video (Video-to-Video) & Dựng MV khớp chuyển động / nhạc

- **Bài toán thực tế:** Bạn có sẵn một clip quay thô bằng điện thoại (dưới 10–15 giây) và muốn biến thành phong cách tuyết rơi, hoạt hình màu nước, hoặc cho nhân vật `@luna` nhảy khớp theo nhịp nhạc và chuyển động camera mẫu.
- **3 phương án theo đúng công cụ:**

| Nhu cầu | Model & Mode | Giới hạn video nguồn | Lưu ý |
|---|---|---|---|
| **Sửa lại video sẵn có (đổi thời tiết, bối cảnh)** | `omni_flash_12` · `components` | Tối đa **15 giây** | Luôn xuất `720p`; hỗ trợ kèm tối đa 5 ảnh thành phần |
| **Chuyển phong cách giữ nguyên chuyển động gốc** | `omni_vids` · `video_to_video` | Tối đa **10 giây** (`mp4`/`mov`/`webm`) | Cần **giây gói trả phí** của Google Vids; độ dài & hướng theo video gốc |
| **Kết hợp Ảnh + Video mẫu + Nhạc nền (`@tag`)** | `dreamina` · `omni` | Theo model (vd Seedance 2.0 / 2.5) | Gọi chéo ảnh, video, audio ngay trong prompt bằng `@luna`, `@move`, `@beat` |

- **Ví dụ A — Omni Flash 1.2 Edit Video (`POST /api/video/generate`):**

```json
{
  "prompt": "chuyển con phố thành bão tuyết rơi dày ban đêm, giữ nguyên góc quay và người đi bộ",
  "model": "omni_flash_12",
  "mode": "components",
  "aspect_ratio": "16:9",
  "reference_video": {
    "path": "D:/clips/street.mp4"
  },
  "reference_images": [
    {
      "path": "D:/refs/winter_mood.png"
    }
  ]
}
```

- **Ví dụ B — Google Vids Video-to-Video (`POST /api/video/generate`):**

```json
{
  "prompt": "@luna nhảy theo điệu múa gốc nhưng toàn bộ khung cảnh biến thành tranh màu nước rực rỡ",
  "model": "omni_vids",
  "mode": "video_to_video",
  "resolution": ["720p"],
  "reference_video": {
    "path": "D:/clips/dance.mp4"
  },
  "reference_images": [
    {
      "path": "D:/refs/luna.png"
    }
  ],
  "remove_logo": true
}
```

- **Ví dụ C — Dreamina Omni (`POST /api/video/generate`):**

```json
{
  "prompt": "@luna dances in sync with @beat, camera sweeps like @move, neon stage lighting",
  "model": "dreamina",
  "mode": "omni",
  "video_length": 5,
  "reference_images": [
    {
      "path": "D:/refs/luna.png"
    }
  ],
  "reference_videos": [
    {
      "path": "D:/clips/move.mp4"
    }
  ],
  "reference_audios": [
    {
      "path": "D:/audio/beat.mp3"
    }
  ]
}
```

- **Mẹo tối ưu:** Khi gửi `{"path": "..."}` trên Dreamina / Flow / Vids, tên `@tag` tự động lấy theo tên file (bỏ đuôi mở rộng), nên hãy đặt tên file ngắn gọn dễ gọi như `luna.png`, `move.mp4`, `beat.mp3`.

---

### Use Case 6: Biến AI Agent (Claude Code / Cursor / Codex / Antigravity) thành Đạo diễn sản xuất qua MCP

- **Bài toán thực tế:** Bạn không muốn viết script HTTP hay bấm từng dòng trên UI — chỉ cần mô tả ý tưởng bằng tiếng Việt cho AI Agent, để agent tự kiểm tra quota, vẽ storyboard xem trước, tạo video và lưu file.
- **Cài đặt 1 chạm (yêu cầu gói MAX & đã bật Server):**
  1. Mở G-Labs Studio → trang **MCP & REST API** → **Khởi động Server**.
  2. Chọn client ở dòng **Kết nối với** → bấm **Sao chép** → dán vào agent câu prompt có dạng:
     `Cài G-Labs Studio MCP vào Claude Code cho tôi: đọc hướng dẫn tại http://127.0.0.1:8765/mcp/setup?key=YOUR_API_KEY rồi làm theo.`
  3. Hoặc cấu hình tay cho **Cursor** (`~/.cursor/mcp.json`):

```json
{
  "mcpServers": {
    "glabs": {
      "url": "http://127.0.0.1:8765/mcp",
      "headers": {
        "Authorization": "Bearer YOUR_API_KEY"
      }
    }
  }
}
```

- **3 câu lệnh thực chiến để giao việc ngay cho AI Agent:**
  1. *Kiểm tra năng lực hiện tại:*
     `"Gọi list_accounts và list_models của G-Labs để báo tôi hôm nay nền tảng nào còn tài khoản sống, chạy được mấy luồng song song, và model video nào đang hỗ trợ 1080p."`
  2. *Làm storyboard duyệt trước:*
     `"Dùng Flow Image (nano_banana_2) tạo 4 khung storyboard tỉ lệ 16:9 cho quảng cáo cà phê phin Việt Nam buổi sáng trên vỉa hè Sài Gòn, bật ảnh preview để tôi duyệt."`
  3. *Tạo video & nâng nét bản thắng cuộc:*
     `"Lấy đường dẫn khung số 2 và số 4 vừa tạo, dùng generate_video với flow/omni_flash_12 tạo 2 clip 6 giây ở 720p, chờ xong rồi báo đường dẫn file MP4."`

- **Mẹo bảo mật:** Tránh dán URL có chứa `?key=...` vào nhóm chat hoặc log chia sẻ công khai.

---

### Use Case 7: Tự động hóa không cần Code với n8n / Make.com / OpenAI SDK

- **Bài toán thực tế:** Mỗi khi bạn thêm 1 dòng ý tưởng mới vào **Google Sheets**, hệ thống tự động gọi G-Labs Studio sinh ảnh/video, lưu lại đường link rồi gửi thông báo kèm file về **Telegram**.

```mermaid
sequenceDiagram
    participant Sheet as "Google Sheets (Kịch bản)"
    participant N8N as "n8n / Make Workflow"
    participant GLabs as "G-Labs Studio (127.0.0.1:8765)"
    participant TG as "Telegram / Google Drive"

    Sheet->>N8N: Có dòng mới (status = "TODO")
    alt Nhánh Ảnh nhanh (Node OpenAI có sẵn)
        N8N->>GLabs: POST /v1/images/generations (Bearer KEY)
        GLabs-->>N8N: 200 OK (data[0].url)
    else Nhánh Video dài (REST bất đồng bộ)
        N8N->>GLabs: POST /api/video/generate (X-API-Key)
        GLabs-->>N8N: 202 Accepted (task_id)
        loop Wait 5s & Poll
            N8N->>GLabs: GET /api/status/{task_id}
            GLabs-->>N8N: pending / running / completed
        end
        N8N->>GLabs: GET /api/files/{filename}
        GLabs-->>N8N: File MP4
    end
    N8N->>TG: Gửi thành phẩm & cập nhật "DONE"
```

- **Cách A — Dùng sẵn thư viện OpenAI (1 bước cho ảnh):** Chỉ cần đổi `base_url` thành `http://127.0.0.1:8765/v1` và `api_key` = khóa Webhook:

```python
from openai import OpenAI

client = OpenAI(base_url="http://127.0.0.1:8765/v1", api_key="YOUR_API_KEY", timeout=700)
img = client.images.generate(
    model="flow/nano_banana_2",
    prompt="a minimal ceramic coffee cup on walnut wood, soft morning light",
    size="1536x1024",
    extra_body={"remove_logo": True}
)
print(img.data[0].url)
```

- **Cách B — Script Python hoàn chỉnh cho Video (tự hỏi trạng thái & tải file an toàn, đã vá kiểm tra origin & đuôi file):** Tham khảo mục `§10.2` trong [WEBHOOK_INTEGRATION.vi.md](WEBHOOK_INTEGRATION.vi.md).

- **Cảnh báo mạng LAN:** Nếu đặt n8n ở máy khác trong mạng nội bộ, **không** dùng HTTP thuần (`0.0.0.0` / `--allow-http`) trên Wi-Fi công cộng hoặc mạng không tin cậy. Hãy giữ `127.0.0.1` và kết nối qua Tailscale, SSH tunnel hoặc reverse proxy có TLS.

---

### Use Case 8: Vận hành Studio Đa tài khoản quy mô lớn (Proxy Isolation & Ghim tài khoản)

- **Bài toán thực tế:** Agency quản lý 10 tài khoản AI cho 3 khách hàng khác nhau. Bạn cần cách ly IP từng tài khoản qua proxy riêng, đo công suất luồng thực tế trước mỗi chiến dịch, và ghim đúng tài khoản dành riêng cho khách VIP.
- **Quy trình API từng bước:**
  1. **Thêm proxy vào kho** (`POST /api/proxies` — đảm bảo đã tích ô *Cho phép Webhook / MCP điều khiển Kho proxy*):

```json
{
  "proxies": [
    {
      "proxy": "203.0.113.10:8080:user1:pass1",
      "name": "ClientA_US1",
      "protocol": "http"
    },
    {
      "proxy": "socks5://user2:pass2@203.0.113.11:1080",
      "name": "ClientB_SG1"
    }
  ]
}
```

  2. **Kiểm tra sức khỏe toàn kho** (`POST /api/proxies/check` với body `{}`), rồi hỏi `GET /api/proxies` tới khi `checking` về `0` (mật khẩu proxy không bao giờ bị lộ trong response).
  3. **Gán proxy cố định cho tài khoản** (`POST /api/proxies/assign`):

```json
{
  "provider": "google",
  "account": "clienta@gmail.com",
  "proxy_id": "3f9c2a71b0de",
  "enabled": true
}
```

  4. **Đo công suất trước khi bắn lô lớn:** Gọi `GET /api/accounts` để đọc `max_concurrent` của từng nền tảng (chỉ gửi lượng công việc vừa sức để tránh hàng chờ dài).
  5. **Ghim đúng tài khoản khi gửi tác vụ cho khách VIP** (`POST /api/image/generate`):

```json
{
  "prompt": "poster sự kiện công nghệ tối giản xanh dương, chữ sắc nét",
  "model": "nano_banana_3",
  "aspect_ratio": "16:9",
  "account": "clienta@gmail.com"
}
```
*(Khi ghim `account`, task tuyệt đối không tự nhảy sang tài khoản khác; nếu tài khoản đó hết hạn mức/tắt, app trả `409 PINNED_ACCOUNT_UNAVAILABLE` để bạn chủ động xử lý).*

---

## Phần 3 — Bảng tra cứu chọn Model & Xử lý lỗi nhanh

### 3.1 Nên chọn nền tảng & model nào?

| Mục tiêu | Lựa chọn đề xuất | Lý do |
|---|---|---|
| **Ảnh chất lượng cao, gốc 2K / upscale 4K & 8K** | Flow `nano_banana_3` | Hỗ trợ suy luận `thinking_level`, 14 tỉ lệ, độ phân giải gốc 2K (trên gói Google AI trả phí) |
| **Tạo ảnh nhanh, số lượng lớn cho video/slide** | Google Pics `nano_pics` hoặc Flow `nano_banana_2` | Pics trả 3–9 ảnh mỗi lượt chỉ tính 1 lượt quota; Flow tự gỡ logo ✦ |
| **Ảnh thiết kế, suy luận bố cục / tra cứu web** | OpenAI (`POST /api/openai/generate`) | Hỗ trợ tối đa 15 ảnh tham chiếu, có `reasoning` và `web_search` |
| **Video nháp thử ý tưởng tiết kiệm credit** | Flow `omni_flash_12` (`resolution: ["360p"]`) | Chi phí thấp nhất, xem chuyển động trước rồi chỉ upscale clip ưng ý lên `720p` |
| **Video đồng nhất nhân vật + giọng nói** | Flow `veo_31_lite` hoặc `omni_flash_12` (`components`) | Hỗ trợ `@tên` từ Kho Nhân vật và giọng đọc Flow |
| **Video chuyển đổi từ clip sẵn có (≤10–15s)** | `omni_flash_12` (`reference_video`) hoặc `omni_vids` (`video_to_video`) | Giữ chuyển động gốc, đổi bối cảnh/phong cách linh hoạt |
| **Ảnh/video 0 credit khuyến mãi** | Dreamina (`Ưu tiên lượt Unlimited`) | Chạy bằng lượt Unlimited miễn phí của tài khoản khi bật công tắc |
| **Phóng to ảnh cũ / ảnh tải về miễn phí** | Local Upscaler (`Real-ESRGAN`) | Chạy trên GPU máy bạn, không cần tài khoản, không tốn quota |

### 3.2 Xử lý nhanh các mã lỗi & sự cố thường gặp

| Lỗi / Hiện tượng | Nguyên nhân | Cách khắc phục ngay |
|---|---|---|
| **`401 Invalid or missing API key`** | Thiếu/sai `X-API-Key` hoặc vừa tạo lại key mới | Sao chép lại API key trong tab **MCP & REST API**; cài lại MCP nếu dùng agent |
| **`400 MODEL_RETIRED`** | Dùng mã model cũ đã ngừng (vd `veo_31_fast`, `veo_31_quality`, `omni_flash`) | Đổi sang `veo_31_lite` hoặc `omni_flash_12` (tra danh sách sống tại `GET /api/models`) |
| **`400 BASE64_NOT_CACHEABLE`** | Gửi base64 lên `/api/preupload` khi có `providers: ["flow"]` | Đổi sang `{"path": "..."}` với đường dẫn file cố định trên máy |
| **`409 PINNED_ACCOUNT_UNAVAILABLE`** | Tài khoản truyền trong trường `account` đang tắt, hết quota hoặc không đủ gói | Bật lại tài khoản, chờ hết giới hạn, hoặc bỏ trường `account` để app tự xoay vòng |
| **`429` / `USER_REQUESTS_THROTTLED`** | Hết hạn mức ngày hoặc gửi dồn quá nhanh | Tăng **Độ trễ giữa các yêu cầu** (`10-20s` / `20-30s`), thêm tài khoản, hoặc bật *Tự đổi model khi hết giới hạn* trên Flow Ảnh |
| **`503 NO_FREE_SLOT`** | Mọi tài khoản dùng được đều đầy slot quá thời gian chờ | Giảm số luồng bắn đồng thời theo `max_concurrent` từ `GET /api/accounts` |
| **Grok chạy chế độ Extension đứng yên** | Chưa cài/bật `Auth Helper`, chưa đăng nhập `grok.com`, hoặc chưa có tab `grok.com` | Mở Chrome đã cài bản `v9.0.22`, đăng nhập `grok.com/imagine`, kiểm tra đèn **App Bridge** màu xanh |
| **Không xóa/tạo được proxy qua API (`403 forbidden`)** | Tắt công tắc an toàn Kho proxy | Tích chọn **Cho phép Webhook / MCP điều khiển Kho proxy** ở trang MCP & REST API |
| **Task `404` khi hỏi `/api/status/{id}`** | Server chỉ giữ 200 task đã hoàn thành gần nhất hoặc app vừa khởi động lại | Lưu kết quả / `results` ngay khi task chuyển sang `completed` |
