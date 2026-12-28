# Thiết kế Kỹ thuật: VideoLab — TikTok Affiliate Video Studio

- **Ngày:** 2026-12-28
- **Nhánh:** `feat/affiliate-video-studio`
- **Phạm vi / Quy mô:** Dự án ứng dụng hoàn chỉnh (Full Project)
- **Trạng thái:** Approved (Auto-Execution Requested — triển khai tự động theo yêu cầu người dùng)

---

## 1. Mục đích & Lý do xây dựng (Intent & Why)

Kho mã nguồn `tody-agent/videolab` hiện tại (fork từ `duckmartians/G-Labs-Studio`) **chỉ chứa tài liệu hướng dẫn, ảnh chụp màn hình và thông số Webhook/Workflow của phần mềm đóng mã nguồn G-Labs Studio** — không có mã nguồn thực thi để tùy biến hay tự vận hành.

Mục tiêu của thiết kế này là biến `videolab` thành một **công cụ sản xuất video tiếp thị liên kết (TikTok Affiliate) hoàn chỉnh, mã nguồn mở, tự chủ 100%**, không phụ thuộc gói thuê bao G-Labs Studio MAX hay khóa Gemini API trả phí:

1. **Đầu vào tối giản 1 link:** Người dùng chỉ cần dán **1 đường dẫn video TikTok mẫu** (tùy chọn chọn nhân vật `@tên`, thêm ghi chú ngắn hoặc đính kèm ảnh sản phẩm riêng).
2. **Vừa học vừa làm (chạy song song):** Trong khi hệ thống đang tải, tách cảnh và dựng ảnh/video, một luồng phân tích song song (không bắt dừng chờ duyệt) sẽ mổ xẻ *vì sao video gốc hiệu quả* (hook, nhịp cắt, góc máy, tâm lý chuyển đổi), hiển thị trực tiếp lên màn hình để người dùng học nghề, đồng thời tự động lưu thành **Thư viện kịch bản xu hướng** có khả năng tự cải tiến dần.
3. **Miễn phí phí bản quyền bên thứ ba & tận dụng tài khoản có sẵn:**
   - Dùng **`agy` CLI** (tài khoản Antigravity sẵn có của người dùng) để đọc trực tiếp cả hình lẫn tiếng của video mẫu, viết kịch bản, biên dịch prompt khóa sản phẩm và kiểm duyệt QA.
   - Dùng **`ffroliva/gflow-cli`** (đăng nhập Google Flow qua Chrome một lần) để tạo frame ảnh **Nano Banana 3 (`nano3`)**, dựng clip **Omni 1.2 Flash (`omni-1.2`) / Veo 3.1 Lite (`veo-lite`)** và quản lý hồ sơ/tín dụng.
4. **An toàn chính sách TikTok Shop & khóa nhất quán sản phẩm:** Tạo **Storyboard & frame ảnh trước bằng Nano Banana 3** với prompt khóa chặt hình dáng, chữ trên bao bì và tỷ lệ kích thước sản phẩm so với bàn tay/cơ thể/vật thể; bắt buộc vượt qua **2 chặng kiểm duyệt đa phương thức tự động (Frame QA → Final Video & TikTok Policy QA)** trước khi xuất thành phẩm `.mp4`.

---

## 2. Mục tiêu, Phi mục tiêu & Điều tối kỵ (Goals, Non-Goals, Anti-Goals)

### Mục tiêu (Goals)
- **Tự động hóa trọn luồng 1 chạm:** Từ 1 link TikTok → xuất thẳng 1 file `.mp4` dọc `9:16` (`1080×1920`) hoàn chỉnh kèm giọng đọc tiếng Việt nhất quán và phụ đề TikTok nằm trong vùng an toàn (có tùy chọn dừng xem lại ở Bước 3 Storyboard và nút sửa/tạo lại riêng từng cảnh bất cứ lúc nào).
- **Giao diện 1 màn hình cố định (Apple HIG / Cupertino):** Gói gọn toàn bộ thao tác trong khung cửa sổ ứng dụng desktop không phải cuộn dọc (`100dvh`, `overflow: hidden` trên màn hình desktop), chia rõ **4 Step** trực quan cùng thanh điều hướng trái tinh gọn 4 mục.
- **Độ nhất quán sản phẩm ≥ 95%:** Khóa chính xác màu sắc, kết cấu, chữ trên nhãn và tỷ lệ kích thước sản phẩm so với bàn tay/người/vật xuyên suốt mọi cảnh quay.
- **Vòng lặp tự cải tiến (Self-Improvement Loop):** Lưu cả (a) công thức kịch bản video xu hướng và (b) bài học sửa prompt từ các lần kiểm duyệt lỗi vào SQLite cục bộ, tự động truy xuất lại để cải thiện các video tạo sau cùng ngành hàng.

### Phi mục tiêu trong v1 (Non-Goals)
- **Không tự động đăng tải lên tài khoản TikTok / TikTok Shop:** Hệ thống chỉ xuất file `.mp4` sạch (kèm gói tùy chọn clip rời + `.srt`) để người dùng chủ động kiểm tra và đăng bằng thiết bị của mình.
- **Không xây trình dựng timeline đa lớp (NLE) như CapCut/Premiere:** Việc ghép cảnh, đồng bộ giọng đọc và đóng phụ đề trong v1 dùng pipeline `ffmpeg` tự động; ai cần hậu kỳ sâu sẽ tải gói clip rời + `.srt`.
- **Không hỗ trợ hosting SaaS đa người dùng trên cloud:** Vì `gflow-cli` và `agy` CLI sử dụng trực tiếp hồ sơ Chrome cục bộ và phiên đăng nhập CLI trên máy tính cá nhân của người dùng.

### Điều tối kỵ — coi như thất bại dù chạy được (Anti-Goals)
- **Biến dạng hoặc sai lệch sản phẩm:** Chai/hộp đổi chữ nhãn, sai màu, méo logo hoặc tỷ lệ khổng lồ/tí hon so với bàn tay (gây lỗi vi phạm *"Sản phẩm không khớp mô tả"* của TikTok Shop).
- **Giao diện dài lê thê hoặc làm phiền bằng popup duyệt bắt buộc:** Không bắt người dùng cuộn nhiều tầng panel hay phải bấm duyệt liên tục trong luồng mặc định 1 link.
- **Chạy song song nhiều lệnh `gflow` trên cùng 1 Chrome profile:** Gây xung đột khóa thư mục profile Playwright, làm sập job hoặc tốn oan credit; tuyệt đối không gọi bước tạo video khi frame ảnh chưa vượt qua Kiểm duyệt Chặng 1.
- **Lọt nội dung vi phạm chính sách TikTok Shop:** Câu thoại cam kết tuyệt đối/chữa bệnh (*"trị dứt điểm 100%"*, *"cam kết hiệu quả ngay"*), hình ảnh nhạy cảm, nội dung gây hiểu lầm hoặc còn dính watermark bên thứ ba.

---

## 3. Ràng buộc kỹ thuật (Constraints)

### 3.1. Môi trường thực thi cục bộ
- Hệ điều hành desktop: **macOS, Windows hoặc Linux** có màn hình hiển thị (cần cho bước đăng nhập `gflow auth login --browser chrome` một lần và các nhánh fallback điều khiển giao diện Flow).
- Thành phần cài sẵn trên máy:
  - Python `3.12+` (khuyến nghị `3.12–3.14` theo yêu cầu của `gflow-cli`) và `uv`
  - Node.js `22+` (cho bước build giao diện Vite/React)
  - `ffmpeg` và `ffprobe` trên `PATH`
  - `yt-dlp` (tải video TikTok mẫu)
  - `agy` CLI (đã đăng nhập tài khoản Antigravity có quyền dùng model đa phương thức)
  - `gflow-cli` cài kèm extra `gflow-cli[tts,chain]` (lệnh kiểm tra: `gflow doctor`, `gflow auth status`, `gflow credits user`) + Chromium qua Playwright
  - *(Tùy chọn)* `rea-video`: nếu được cài đặt trên máy, `learner.py` dùng để tách cảnh & trích siêu dữ liệu chi tiết hơn; nếu chưa cài, tự fallback sang tách cảnh bằng `ffmpeg` (`scdet`) + contact sheet gửi `agy` (không yêu cầu tách nhạc nền/stem ở v1).

### 3.2. Ràng buộc của `ffroliva/gflow-cli` (đã xác minh từ tài liệu upstream)
- **Cơ chế phiên & đồng thời:** Mỗi lệnh `gflow` dùng trình duyệt tự khởi động Chrome riêng cho `--profile <name>`. Do đó toàn bộ lệnh `gflow` phải đi qua **hàng đợi tuần tự theo từng profile (`concurrency = 1` cho mỗi profile Google Flow)**. Trong v1, **mỗi lượt chạy (`run`) gắn cố định với 1 profile Google Flow duy nhất** (`runs.profile_name` + `runs.flow_project_id`) để đảm bảo `project_id` luôn thuộc đúng tài khoản; nếu người dùng cấu hình `N` profile trong mục *Kết nối & Tín dụng*, hệ thống có thể chạy song song tối đa `N` **lượt chạy khác nhau** trong hàng đợi.
- **Quy tắc truyền ảnh tham chiếu trên `flow.google.com`:** Trên các tài khoản đã chuyển sang host `flow.google.com`, `gflow image i2i` chỉ nhận ổn định **đường dẫn file cục bộ (`--ref /abs/path/file.png`, lặp lại được tối đa 14 ảnh với `nano3`)**, không đảm bảo UUID hay cú pháp `@Name` nội bộ. Vì vậy, mọi ảnh sản phẩm (`product_ref_*.png`) và ảnh nhân vật (`face.png`, `body.png`) **bắt buộc lưu file PNG/JPEG trên đĩa cục bộ** và truyền bằng đường dẫn tuyệt đối `--ref` vào `gflow image i2i --model nano3`. Cách này chạy đồng nhất trên cả `flow.google.com` lẫn `labs.google`.
- **Giới hạn `gflow video i2v`:**
  - `omni-1.2`: hỗ trợ `3–15` giây (`--duration`), 7 ảnh tham chiếu ở chế độ r2v; chạy với `--initial-frame <frame.png> --aspect 9:16`.
  - `veo-lite`: chế độ mặc định **8 giây** ở `9:16` (`--initial-frame` cục bộ, không truyền `--duration`/`--resolution`/`--end-frame`) có thể chạy qua direct HTTP/headless nhanh và tiết kiệm tín dụng hơn.
- **Chi phí & an toàn credit:** Các lệnh kiểm tra (`gflow auth status`, `gflow credits user`, `gflow models list`, `gflow doctor`) đều miễn phí. Chỉ tạo ảnh/video sau khi prompt đã qua lọc chính sách text; riêng tạo video chỉ chạy sau khi frame đã pass QA Chặng 1.

### 3.3. Ràng buộc của `agy` CLI (đã xác minh từ `JuneYaooo/rea-video/rea_video/agy.py`)
- Gọi qua subprocess:
  ```text
  agy -p <prompt> --output-format json --sandbox --print-timeout <N>s [--model <model_id>]
  ```
  Mặc định **không ép cứng `--model`** nếu người dùng chưa chọn trong phần Cài đặt để `agy` tự dùng model hợp lệ trên tài khoản hiện tại.
- Đọc media (`.mp4`, `.png`, `.jpg`): sao chép file cần kiểm tra vào một thư mục tạm cô lập (`cwd=tmp`), yêu cầu `agy` gọi tool `read_file` mở lần lượt từng file (không chạy shell tách frame thủ công) để mô hình nhìn video theo thời gian thực và nghe cả âm thanh gốc, trả về duy nhất 1 JSON object.
- Giới hạn đồng thời qua `threading.Semaphore` / `asyncio.Semaphore` (mặc định `2` tác vụ `agy` song song để tránh nghẽn quota).
- Cơ chế cache theo SHA-1 của `(prompt, media bytes, model)` trong `data/cache/agy/` để tiết kiệm thời gian và quota khi người dùng chỉ sửa lại 1 cảnh lẻ.

---

## 4. Các phương án kiến trúc đã cân nhắc (Approaches)

### A. Động cơ tạo ảnh & video
| Phương án | Điểm mạnh | Đánh đổi | Kết luận |
|---|---|---|---|
| **G-Labs Studio Local Webhook/MCP (`127.0.0.1:8765`)** | Tận dụng dàn tài khoản quay vòng sẵn có trong G-Labs nếu đã mua app | Repo `videolab` không chứa mã nguồn G-Labs; đóng mã nguồn; bắt buộc mua gói **MAX** hàng tháng | Loại |
| **Gemini API trực tiếp (`google-genai` SDK)** | Headless thuần REST/SDK, không phụ thuộc Chrome | Tính phí trực tiếp theo token/ảnh/giây qua GCP Billing thay vì tận dụng hạn mức Google Flow sẵn có | Loại *(chừa ngõ mở rộng qua cờ `--provider gemini` có sẵn của `gflow image`)* |
| **`ffroliva/gflow-cli` + `agy` CLI + `rea-video` + `ffmpeg`** | **Mã nguồn mở 100%**, không tốn phí bản quyền bên thứ ba, dùng trực tiếp phiên đăng nhập Google Flow (`nano3`, `omni-1.2`, `veo-lite`) & Antigravity có sẵn | Cần đăng nhập Chrome 1 lần, hàng đợi tuần tự 1 job/profile | **ĐÃ CHỌN** |

### B. Vỏ ứng dụng & Giao diện người dùng
| Phương án | Điểm mạnh | Đánh đổi | Kết luận |
|---|---|---|---|
| **Web Dashboard cuộn dọc nhiều panel** | Dễ nhồi tất cả thông số cùng lúc | Phải cuộn nhiều, rối mắt, trái yêu cầu "1 màn hình đơn giản" | Loại |
| **Đóng gói Desktop bằng Tauri/Electron** | Có file cài `.dmg`/`.exe` riêng | Đóng gói kèm Python, `uv`, Playwright, `ffmpeg`, `yt-dlp`, `agy` rất nặng và chậm mỗi lần cập nhật | Loại |
| **Local Web App (`FastAPI` + `React/Vite`) khóa 1 màn hình `100dvh` + cửa sổ `--app`** | Mở như app desktop không thanh địa chỉ bằng 1 lệnh; phát triển & cập nhật nhanh; dễ kiểm soát SSE stream và hàng đợi Python | Cần chạy local server trên `127.0.0.1:8420` (tự khởi chạy qua script launcher `start.sh` / `start.bat`) | **ĐÃ CHỌN** |

---

## 5. Thiết kế chi tiết (Decided Design & Architecture)

### 5.1. Giao diện 1 màn hình cố định — 4 Step chuẩn Apple HIG / Cupertino

Khung cửa sổ chính khóa cứng ở `100dvh` (`overflow: hidden` trên desktop `>= 1024px`, tự chuyển cuộn mượt trên màn hình nhỏ). Tông màu sáng/tối đồng bộ hệ thống, phân cấp bằng typography, khoảng thở và viền mảnh, không hiệu ứng đèn neon hay card lồng nhiều lớp.

#### Thanh điều hướng trái (Sidebar tinh gọn — 4 mục)
1. **`Tạo Video Affiliate`**: Không gian làm việc 4 Step chính.
2. **`Kho Nhân Vật`**: Quản lý nhân vật cục bộ (ảnh chân dung `face.png`, ảnh toàn thân `body.png`, giọng đọc mặc định, ghi chú phong cách). Hỗ trợ 3 cách thêm: tải ảnh có sẵn, đồng bộ danh sách tên từ `gflow character list` (kèm hướng dẫn bổ sung ảnh cục bộ nếu host `flow.google.com`), hoặc tạo bảng nhân vật 3 góc mới bằng `nano3` theo mẫu `System-Prompt_CHARACTER-SHEET-GENERATOR.md`.
3. **`Kho Xu Hướng`**: Danh sách các công thức video thắng đã học (lọc theo ngành hàng: *Tất cả / Mỹ phẩm / Gia dụng / Thời trang / Ẩm thực / Công nghệ / Khác* và ô tìm kiếm). Mỗi thẻ hiển thị Hook, nhịp cắt, lý do hay, điểm thắng (`win_score`), tỷ lệ QA đạt lần đầu và nút **`Áp dụng vào Bước 1`**. Ngoài ra có mục phụ **`Bài học sửa lỗi QA`** cho phép xem/bật/tắt các quy tắc tránh lỗi prompt mà hệ thống đã tự rút ra.
4. **`Kết nối & Tín dụng`**: Bảng kiểm tra sức khỏe 1 màn hình (`gflow doctor`, `gflow auth status`, `gflow credits user`, `agy --version`, `ffmpeg`, `yt-dlp`), nút mở cửa sổ đăng nhập Google Flow (`gflow auth login --browser chrome`), quản lý danh sách profile Flow (1 hoặc nhiều profile để tăng tốc song song), chọn model video mặc định (`omni-1.2` chất lượng linh hoạt 3–15s vs `veo-lite` nhanh/tiết kiệm), chọn model `agy` (mặc định: để trống cho tài khoản tự chọn) và cấu hình nhạc nền/giọng đọc mặc định.

Ở chân sidebar hiển thị pill trạng thái trực tiếp (`gflow · Đã nối` + số credit còn lại) và nhấn vào mở popover chi tiết (`gflow-cli` + `agy` CLI + `rea-video`). Trên thanh tiêu đề đỉnh cửa sổ có nút popover gọn **`Gần đây`** (10 lượt chạy gần nhất) để mở lại nhanh thành phẩm cũ hoặc tiếp tục lượt chạy dang dở sau khi khởi động lại app — giữ nguyên 4 mục sidebar sạch thoáng.

#### Quy trình 4 Step (Thanh Segmented Control ở đỉnh vùng làm việc)
Người dùng có thể chuyển thẳng giữa các bước đã xong hoặc đang xem bất cứ lúc nào:

- **Bước 1 — `1 · Nhập Link` (Tối giản, căn giữa):**
  - Thanh nhập URL TikTok (`Dán link video TikTok mẫu...` — hỗ trợ video tiếng Việt, ngoại ngữ hoặc không lời/chỉ có nhạc; đầu ra luôn là kịch bản & giọng đọc tiếng Việt) kèm nút phụ **`Tải file .mp4`** (dự phòng khi link TikTok bị chặn) + nút chính **`Bắt đầu tạo →`**.
  - Nếu người dùng bấm **`Áp dụng vào Bước 1`** từ `Kho Xu Hướng`, một chip `Công thức đã ghim: <tên> ×` hiện ngay trên thanh nhập. Mặc định vẫn giữ ô link TikTok để lấy sản phẩm & đối chiếu nhịp cắt (kết hợp với công thức đã ghim); **nếu đã đính kèm ảnh sản phẩm riêng**, người dùng có thể để trống ô link để tạo thẳng từ công thức đã ghim + ảnh sản phẩm.
  - 1 hàng 3 tùy chọn gọn gàng ngay bên dưới (đều không bắt buộc):
    - `Nhân vật`: *Tự động (Tay cầm / POV giấu mặt — mặc định)*, *Tự sinh gương mặt AI mới mỗi lượt*, hoặc chọn nhân vật trong `Kho Nhân Vật`.
    - `Mẫu sản phẩm`: *Tự khóa từ video gốc* hoặc tải lên 1–4 ảnh sản phẩm nét cao (hỗ trợ cả ảnh nét hơn của cùng sản phẩm lẫn thay sang sản phẩm mới — khi tải ảnh lên sẽ hiện thêm ô ngắn `Tên / điểm nổi bật SP`).
    - `Ghi chú thêm`: VD *"Đổi bối cảnh sang bàn gỗ nắng sớm, tông ấm tự nhiên"*.
  - Checkbox nhỏ ở đáy: **`Dừng xem lại ở Bước 3 (Storyboard) trước khi xuất video`** (mặc định **TẮT** để chạy thẳng 1 mạch từ link ra video).

- **Bước 2 — `2 · Phân tích & Học` (Vừa học vừa làm, chạy song song):**
  - Thanh tiến độ mảnh trên cùng cập nhật theo thời gian thực qua SSE (VD: *"Chạy song song: Đang dựng frame 3/4 bằng Nano Banana 3..."*) + nút **`Sang Bước 3: Storyboard →`**.
  - Chia 2 cột vừa khít 1 màn hình:
    - Cột trái: Ảnh/preview dọc `9:16` của video TikTok gốc + thông số cơ bản (thời lượng, số cảnh cắt, ngôn ngữ gốc) + 4 nút chọn nhịp thời gian (`0–3s`, `3–8s`, `8–14s`, `14–20s`) hiện phân tích ngắn.
    - Cột phải: Lưới `2×2` gồm **4 bài học cốt lõi** giải thích *tại sao video gốc giữ chân và ra đơn* (Hook, Nhịp cắt, Tỷ lệ khung hình/cầm sản phẩm, Tâm lý CTA an toàn) + xác nhận *"Đã tự lưu vào Kho Xu Hướng"*.

- **Bước 3 — `3 · Storyboard & SP` (Xem trọn vẹn cùng lúc, sửa lẻ 1 chạm):**
  - Thanh tóm tắt mảnh **`Khóa mẫu @product`** ở đỉnh: hình crop mẫu sản phẩm đối chiếu bàn tay, chiều cao ước tính, tỷ lệ so với bàn tay, chuỗi chữ nguyên văn trên nhãn, điểm đồng nhất trung bình + nút **`Tiếp tục: Kiểm duyệt & Xuất →`**.
  - Lưới **4 cột ngang (`9:16`)** (nếu kịch bản có 5–6 cảnh thì dùng carousel vuốt ngang snap-align giữ nguyên chiều cao 1 màn hình) hiển thị từng frame **Nano Banana 3** đã tạo: nhãn thời lượng, độ phân giải (`2K`/`1K`), trạng thái QA (`Khớp 99.x%`, `Tự sửa lần 2 · 99.x%`, hoặc `Cần sửa tay` nếu hết 2 lượt tự sửa), 2 dòng lời thoại và nút **`Chỉnh sửa cảnh`**.
  - **Chặn cứng (Hard-stop):** Ngay cả khi tắt checkbox dừng xem ở Bước 3, nếu bất kỳ frame nào **vẫn trượt QA Chặng 1 sau 2 lần tự sửa**, hệ thống tự động dừng tại Bước 3 (không tiêu credit tạo video cho frame lỗi) và đánh dấu đỏ đúng cảnh cần người dùng chỉnh/đổi ảnh mẫu.
  - Bấm **`Chỉnh sửa cảnh`** mở `<dialog>` native (chỉnh lời thoại/phụ đề, bối cảnh mới, prompt Nano Banana 3 đã khóa `@product` và thời lượng cảnh) với nút **`Tạo lại cảnh này`** — chỉ re-render đúng cảnh đó và cập nhật lại kiểm duyệt/video liên quan.

- **Bước 4 — `4 · Kiểm duyệt & Xuất` (Xem trước + Bảng chính sách + Xuất):**
  - Cột trái: Trình phát dọc `9:16` phát file `final.mp4` (kèm phụ đề TikTok hiển thị ngay trên vùng an toàn) + nút chuyển nhanh từng cảnh.
  - Cột phải: Bảng **4 hạng mục kiểm duyệt cuối** (1. *Đồng nhất sản phẩm & kích thước*, 2. *Ngôn từ & cam kết TikTok Shop*, 3. *Bối cảnh mới & sạch watermark*, 4. *Khung hình & giải phẫu bàn tay*). Cảnh nào còn lỗi/cảnh báo sau lượt tự sửa hiện nút **`Sửa nhanh cảnh X`**.
  - Cụm nút xuất nằm gọn cuối cột phải:
    - Nút chính: **`Xuất video hoàn chỉnh (.mp4)`** — **khóa cứng** nếu trượt chính sách TikTok (`audio_policy_clean` hoặc `watermark_free`); nếu chỉ còn cảnh báo hình ảnh/chuyển động mềm sau khi đã hết lượt tự sửa thì hiện nút xác nhận phụ **`Vẫn xuất (kèm cảnh báo)`** và không cộng điểm `win_score`.
    - Nút phụ: **`Tải bộ clip rời + phụ đề (.srt)`** và **`Mở lại trong thư mục dự án`**.

---

### 5.2. Kiến trúc Backend & Pipeline Song song

```text
videolab/
├── backend/
│   ├── app.py                  # FastAPI server (127.0.0.1:8420), REST + SSE
│   ├── config.py               # Paths, defaults, profile settings
│   ├── db.py                   # SQLite schema (runs, shots, characters, trend_formulas, qa_fix_rules)
│   ├── pipeline/
│   │   ├── orchestrator.py     # Dual-track async coordinator + state machine + cancellation
│   │   ├── ingestor.py         # yt-dlp TikTok downloader + local mp4 upload fallback
│   │   ├── agy_client.py       # Subprocess wrapper around `agy -p ... --output-format json` + SHA-1 cache
│   │   ├── gflow_runner.py     # Per-profile sequential queue (concurrency=1/profile) for `gflow` CLI
│   │   ├── learner.py          # Track A: optional rea-video (w/ ffmpeg scdet fallback) + agy breakdown
│   │   ├── product_lock.py     # Best-frame selector, crop, optional `gflow image layers`, ProductLockSpec
│   │   ├── script_planner.py   # Script + beat mapping + TikTok Shop VN text policy filter
│   │   ├── prompt_compiler.py  # 6-block precision Nano Banana 3 & motion prompt compiler
│   │   ├── frame_generator.py  # `gflow image i2i --model nano3 --aspect 9:16 --ref ...`
│   │   ├── video_generator.py  # `gflow video i2v --initial-frame ... --model omni-1.2|veo-lite`
│   │   ├── qa_auditor.py       # Stage-1 Frame QA + Stage-2 Final Video & TikTok Policy QA
│   │   ├── voice_tts.py        # `gflow voice tts --provider edge` / edge-tts Vietnamese neural voice
│   │   └── assembler.py        # FFmpeg clip trim/pad, optional local BGM mix, safe-zone ASS subtitle burn-in
│   └── data/                   # SQLite DB, characters/, bgm/, cache/, runs/<run_id>/ (gitignored)
├── frontend/                   # React + TypeScript + Vite (Cupertino 1-screen 4-step UI)
├── scripts/
│   ├── setup.sh / setup.ps1    # Check/install uv, gflow-cli[tts,chain], chromium, yt-dlp, ffmpeg check
│   └── start.sh / start.bat    # Start FastAPI + open borderless desktop window (Chrome/Edge --app)
└── docs/
    ├── superpowers/specs/      # Design specs
    └── legacy-glabs/           # Lưu trữ tài liệu G-Labs Studio cũ (tham khảo)
```

#### Sơ đồ luồng chạy song song (Dual-Track Orchestration)

```mermaid
flowchart TD
    A["Bước 1: 1 Link TikTok (+ tùy chọn @Nhân vật / Ảnh SP / Ghi chú)"] --> B["Ingestor (yt-dlp → source.mp4)"]
    B --> TA["Luồng A · Học song song (không chặn luồng B)"]
    B --> TB1["Luồng B1 · Khóa mẫu sản phẩm (Product Lock Spec + Ref PNG)"]

    TA --> TA1["rea-video / ffmpeg scdet tách cảnh & contact sheet"]
    TA1 --> TA2["agy CLI phân tích Hook, nhịp cắt, ngôn ngữ gốc → bài học VI"]
    TA2 --> TA3["Stream thẻ bài học lên Bước 2 (SSE)"]
    TA2 --> DB[("SQLite: Kho Xu Hướng & QA Fix Rules")]

    DB -. "Truy xuất Top-3 công thức (+ công thức đã ghim) + Top-5 QA rules" .-> TB2["Luồng B2 · Lập kịch bản VI + Lọc chính sách TikTok Shop VN"]
    TB1 --> TB2
    TB2 --> TB3["Luồng B3 · Biên dịch prompt 6 khối & tạo frame Nano Banana 3 (gflow)"]
    TB3 --> QA1{"QA Chặng 1 (agy soi ảnh gốc vs frame)"}
    QA1 -- "Lỗi & còn lượt (≤2)" --> PATCH1["Ghi qa_fix_rules + Vá prompt"] --> TB3
    QA1 -- "Hết 2 lượt vẫn lỗi" --> HARDSTOP["Dừng cứng tại Bước 3 (không tiêu credit video)"]
    QA1 -- "Đạt" --> PAUSE{"Bật dừng xem Bước 3?"}
    PAUSE -- "Có" --> WAIT["Chờ người dùng bấm Tiếp tục"]
    PAUSE -- "Không" --> TB4["Luồng B4 · TTS trước → đặt --duration → clip Omni 1.2/Veo Lite → FFmpeg"]
    WAIT --> TB4
    TB4 --> QA2{"QA Chặng 2 (agy xem & nghe final.mp4)"}
    QA2 -- "Lỗi & còn lượt (≤1)" --> ROUTE["Định tuyến sửa: thoại→TTS | watermark→crop/frame | motion→clip"] --> TB4
    QA2 -- "Đạt (hoặc cảnh báo mềm + xác nhận)" --> DONE["Bước 4 · Hoàn tất & xuất .mp4"]
    DONE --> DB
```

*(Lưu ý đồng bộ: `TB2` chờ `TB1` hoàn tất và chờ cấu trúc nhịp cắt từ `TA2` — với timeout ngắn hoặc fallback `TA1` — để kịch bản mới học đúng nhịp của video vừa đưa vào. Ở `TB4`, **tạo giọng đọc `edge-tts` trước** để độ dài phát âm thực tế quyết định `--duration` của `omni-1.2` (hoặc giới hạn lời thoại ≤ 7.5s/cảnh khi dùng `veo-lite` 8s), đảm bảo lời đọc không bị cắt cụt hay tua nhanh méo tiếng.)*

---

### 5.3. Đặc tả khóa sản phẩm & Biên dịch prompt Nano Banana 3 (`ProductLockSpec` & 6-Block Prompt)

#### Cấu trúc JSON `ProductLockSpec` (do `product_lock.py` sinh ra qua `agy`)
```json
{
  "category": "Mỹ phẩm",
  "product_name": "Serum Vitamin C 15%",
  "reference_images": [
    "/abs/path/runs/<id>/product_refs/ref_front.png",
    "/abs/path/runs/<id>/product_refs/ref_scale_hand.png"
  ],
  "exact_label_text": ["VITAMIN C", "15% SERUM", "30ML"],
  "geometry": "Chai thủy tinh hình trụ đứng, vai bo tròn, nắp ống nhỏ giọt",
  "colors_materials": "Thân thủy tinh nâu hổ phách bán trong suốt, nắp cao su & cổ nhựa đen mờ, nhãn giấy trắng chữ đen và điểm nhấn cam đất",
  "estimated_dimensions_cm": { "height": 9.5, "width": 3.2, "depth": 3.2 },
  "scale_anchors": {
    "hand_height_ratio": 0.55,
    "prop_comparison": "Cao khoảng 2/3 chiều cao lon nước ngọt 330ml, nằm gọn trong lòng bàn tay người lớn"
  },
  "immutable_invariants": [
    "Giữ nguyên tuyệt đối chính tả và bố cục nhãn mặt trước",
    "Không đổi màu thủy tinh nâu hổ phách thành trong suốt hoặc vàng nhạt",
    "Không tự thêm tem giảm giá, huy hiệu chứng nhận hay logo hãng khác"
  ]
}
```

- Khi người dùng **tải ảnh sản phẩm riêng**, `product_lock.py` bỏ qua bước trích frame từ video gốc và chạy `agy` trực tiếp trên các ảnh người dùng cung cấp (chính xác hơn).
- Khi người dùng **chỉ nhập 1 link TikTok**, `agy` quét contact sheet của các cảnh có sản phẩm rõ nét nhất (ít mờ chuyển động, không bị che bởi chữ TikTok), trích xuất 2–3 frame chuẩn (ưu tiên 1 góc chính diện sản phẩm + 1 góc bàn tay cầm để giữ chuẩn tỷ lệ). Nếu `gflow image layers` được bật và tài khoản hỗ trợ, có thể tách nền sạch sản phẩm; mặc định dùng crop có lề an toàn để không phụ thuộc gói trả phí đặc thù của `layers`.

#### Khuôn Prompt 6 khối cho Nano Banana 3 (`gflow image i2i --model nano3`)
Mỗi prompt ảnh do `prompt_compiler.py` lắp ráp bằng tiếng Anh tối ưu cho `nano3` gồm đúng 6 khối theo thứ tự:
1. **Reference Binding:** Nêu rõ thứ tự từng file `--ref` (VD: *"Image 1 and Image 2 are the exact ground-truth product photos. Image 3 is the exact creator identity reference."*).
2. **Product Verbatim Lock:** Mô tả hình khối, chất liệu, màu sắc và nguyên văn chữ trên nhãn (`exact_label_text`), cấm thay đổi hay thêm chi tiết lạ.
3. **Relative Scale Lock:** Quy định cứng tỷ lệ vật lý (`height 9.5cm`, `0.55 ratio to adult palm and fingers`, hoặc kích thước so với mặt bàn/đạo cụ cụ thể trong cảnh).
4. **New Environment & UGC Lighting:** Bối cảnh mới hoàn toàn khác video gốc (đảm bảo tránh trùng lặp bản quyền hình ảnh), ánh sáng tự nhiên kiểu quay smartphone UGC chân thực, tiêu cự ống kính phù hợp. Khi chạy với giọng đọc `edge-tts` mặc định, **ưu tiên góc quay B-roll / tay cầm sản phẩm / phản ứng mỉm cười không mấp máy môi nói** (tránh lỗi lệch khẩu hình lip-sync).
5. **TikTok `9:16` Safe-Zone Framing:** Chừa thoáng vùng **22% đáy màn hình** (cho phụ đề & nút giỏ hàng TikTok Shop) và **15% mép phải** (cho cột nút Like/Comment/Share).
6. **Negative & Policy Constraints:** Không watermark, không logo nền tảng cũ, bàn tay đủ 5 ngón tự nhiên, không hiển thị tuyên bố y tế hay chữ quảng cáo cường điệu lên ảnh.

*(Quy tắc bám sát sự thật cho `script_planner.py`: lời thoại mới **chỉ bám vào chữ thật trên nhãn `exact_label_text`, đặc điểm nhìn thấy được và `Ghi chú thêm` của người dùng** — không tự bịa giá bán, khuyến mãi hay sao chép tuyên bố công dụng chưa kiểm chứng từ video TikTok gốc.)*

#### Lệnh gọi `gflow-cli` chuẩn hóa (qua hàng đợi tuần tự per-profile)
- Tạo project gom theo mỗi lượt chạy:
  ```bash
  gflow project create --title "videolab-<run_id>" --json
  ```
- Tạo frame ảnh Nano Banana 3:
  ```bash
  gflow image i2i "<compiled_6block_prompt>" \
    --model nano3 \
    --aspect 9:16 \
    --ref "<product_ref_1.png>" \
    [--ref "<product_ref_2.png>"] \
    [--ref "<char_face.png>"] \
    --project "<project_id>" \
    --out-file "<runs/run_id/frames/shot_01.png>" \
    --profile "<profile_name>"
  ```
- Tạo clip video từ frame đã pass QA Chặng 1:
  - Chế độ mặc định (`omni-1.2`, linh hoạt thời lượng):
    ```bash
    gflow video i2v \
      --initial-frame "<runs/run_id/frames/shot_01.png>" \
      "<motion_prompt>" \
      --model omni-1.2 \
      --aspect 9:16 \
      --duration <shot_seconds> \
      --project "<project_id>" \
      --out-file "<runs/run_id/clips/shot_01.mp4>" \
      --profile "<profile_name>"
    ```
  - Chế độ nhanh/tiết kiệm (`veo-lite`, 8s chuẩn headless):
    ```bash
    gflow video i2v \
      --initial-frame "<runs/run_id/frames/shot_01.png>" \
      "<motion_prompt>" \
      --model veo-lite \
      --aspect 9:16 \
      --project "<project_id>" \
      --out-file "<runs/run_id/clips/shot_01.mp4>" \
      --profile "<profile_name>"
    ```
    *(Lưu ý: với `veo-lite` không truyền `--duration`, sau đó `ffmpeg` tự cắt khớp đúng thời lượng thoại `shot_seconds`.)*

---

### 5.4. Bộ kiểm duyệt 2 chặng & Chính sách TikTok Shop Việt Nam

#### Lớp 0 — Lọc văn bản trước khi tạo ảnh/thoại (Deterministic + `agy`)
- Bộ từ khóa cảnh báo (cấu hình trong `backend/policies/tiktok_shop_vn.yaml`, dễ mở rộng):
  - Cam kết tuyệt đối: *"100%"*, *"cam kết khỏi"*, *"trị dứt điểm"*, *"hiệu quả tức thì"*, *"vĩnh viễn"*, *"chữa khỏi bệnh"*.
  - So sánh hạ thấp / gây sợ hãi cực đoan / định hướng ngoài nền tảng (*"qua Zalo"*, *"chuyển khoản ngoài"*, *"mua chỗ khác hàng giả"*).
- Khi phát hiện từ nhạy cảm, `script_planner.py` yêu cầu `agy` viết lại bằng **ngôn ngữ chia sẻ trải nghiệm cá nhân mềm mại** (VD: *"dùng thử thấy thấm khá nhanh và dễ chịu"* thay vì *"cam kết trắng bật tông sau 3 ngày"*).

#### Chặng 1 — Pre-Video Frame QA (sau mỗi frame `nano3`, trước khi tiêu credit video)
`agy` mở `[product_refs..., shot_XX.png]` và chấm JSON theo ngưỡng cứng:
- `product_identity` (`0–100`): Pass khi `>= 90` (hình khối, màu nắp/thân, tỷ lệ thiết kế).
- `label_text_legibility` (`0–100` hoặc `N/A` nếu cảnh quay sau/xa): Pass khi `>= 85` (không sai chính tả, không chữ AI vô nghĩa).
- `scale_accuracy` (`0–100`): Pass khi `>= 90` (tỷ lệ sản phẩm so với bàn tay/người/mặt bàn hợp lý).
- `anatomy_and_artifacts` (`bool`): Pass khi không biến dạng bàn tay/ngón tay, không sản phẩm lơ lửng vô lý.
- `policy_visual_clean` (`bool`): Pass khi không có watermark cũ, hình ảnh phản cảm hoặc chữ cam kết vi phạm.

Nếu trượt → sinh `patch_instruction` cụ thể (VD: *"Enlarge product slightly relative to fingertips and orient front label squarely toward camera"*), **lưu thành `qa_fix_rules` nếu lỗi lặp lại**, và chạy lại tối đa **`2` lần**. Nếu hết `2` lần vẫn trượt → **dừng cứng (hard-stop) tại Bước 3**, không gọi bước tạo video để tránh tốn oan credit và làm nổi bật cảnh lỗi chờ người dùng sửa tay hoặc đổi ảnh sản phẩm.

#### Chặng 2 — Final Video & Policy QA (sau khi `ffmpeg` ghép `final.mp4`)
`agy` xem & nghe toàn bộ `final.mp4` từ đầu đến cuối, kiểm tra:
- `temporal_product_consistency`: sản phẩm có bị biến hình/nhấp nháy đổi nhãn giữa clip chuyển động không.
- `audio_policy_clean`: nghe lại giọng đọc tiếng Việt + đối chiếu phụ đề xem có phát âm/từ nhạy cảm vi phạm TikTok Shop không.
- `watermark_free`: sạch dấu logo TikTok cũ/AI watermark.
- `visual_flow_and_pacing`: chuyển cảnh mượt, phụ đề dễ đọc, không che mặt/sản phẩm, không đè nút giỏ hàng góc trái dưới.

**Định tuyến tự sửa ở Chặng 2 (tối đa `1` lần/hạng mục, luôn chạy lại QA Chặng 2 sau khi sửa):**
- Trượt `audio_policy_clean` → định tuyến về `script_planner` viết lại câu thoại an toàn → tạo lại `edge-tts` → ghép lại `ffmpeg` *(không tốn credit video)*.
- Trượt `watermark_free` → nếu watermark ở mép viền thì `assembler` crop an toàn; nếu nằm trong khung thì tạo lại frame `nano3` rồi clip tương ứng.
- Trượt `temporal_product_consistency` hoặc lỗi chuyển động → hạ biên độ chuyển động trong `motion_prompt`, render lại đúng cảnh lỗi bằng `gflow video i2v` → ghép lại `final.mp4`.

**Cổng xuất cuối ở Bước 4:**
- Nếu vẫn trượt **chính sách cứng** (`audio_policy_clean` hoặc `watermark_free`) → **khóa cứng** nút `Xuất video hoàn chỉnh (.mp4)`.
- Nếu chỉ còn cảnh báo hình ảnh/chuyển động mềm sau khi hết lượt tự sửa → cho phép bấm nút phụ `Vẫn xuất (kèm cảnh báo)` nhưng **không cộng `win_score`**.

---

### 5.5. Cơ chế Tự cải tiến (SQLite `data/videolab.db`)

Các bảng cốt lõi:
- `runs`: Lưu trạng thái từng lượt tạo (`id`, `source_url`, `pinned_formula_id`, `character_id`, `profile_name`, `flow_project_id`, `status`, `step`, `pause_at_step3`, `video_model`, `output_mp4`, `qa_status`, `error`, `created_at`).
- `shots`: Lưu từng cảnh của mỗi lượt (`run_id`, `shot_index`, `duration_sec`, `script_vi`, `background_vi`, `image_prompt_en`, `motion_prompt_en`, `frame_path`, `clip_path`, `tts_path`, `qa1_json`, `qa1_retries`, `qa2_status`, `qa2_retries`).
- `characters`: Lưu nhân vật cục bộ (`id`, `name`, `face_path`, `body_path`, `voice_id`, `notes`).
- `trend_formulas`: Kho kịch bản xu hướng (`id`, `source_url`, `category`, `title`, `hook_pattern`, `pacing_sec_per_cut`, `beat_map_json`, `lessons_json`, `why_it_works`, `win_score`, `usage_count`, `qa_pass_first_try_count`, `created_at`).
- `qa_fix_rules`: Bộ nhớ sửa lỗi prompt (`id`, `category`, `failure_type`, `rule_en`, `source_note`, `enabled`, `hit_count`, `created_at`).

**Cơ chế cộng điểm tự học:**
- Mỗi video mới hoàn tất tạo ra 1 `trend_formulas` (nếu chưa trùng URL).
- Khi một lượt chạy sử dụng công thức X mà **đạt QA Chặng 1 & Chặng 2 ngay lần đầu** → `+1 win_score`; khi người dùng bấm **`Xuất video hoàn chỉnh (.mp4)`** trên video **đạt chuẩn sạch (không có cảnh báo QA)** → `+2 win_score`. Video xuất kèm cảnh báo mềm không cộng điểm.
- Khi lỗi QA Chặng 1 được khắc phục thành công nhờ một đoạn prompt vá, trích thành quy tắc ngắn tiếng Anh vào `qa_fix_rules` để các lần sau cùng ngành hàng tự động chèn sẵn vào khối Negative/Lock của `prompt_compiler.py`.

---

### 5.6. Định tuyến lỗi & Phục hồi (Error Handling)
- **Lỗi tải link TikTok (`yt-dlp`):** Tự động thử fallback đọc cookie trình duyệt (nếu người dùng bật) → nếu vẫn thất bại, hiển thị thông báo rõ ngay ở Bước 1 với nút kéo/thả file `.mp4` cục bộ.
- **`gflow` hết phiên đăng nhập (exit auth):** Hàng đợi tạm dừng an toàn, đẩy thông báo SSE kèm nút mở **`Kết nối & Tín dụng → Đăng nhập lại Google Flow`**, không mất các frame đã render xong trước đó.
- **`agy` hết phiên / timeout:** Tự retry tối đa 1 lần cho timeout tạm thời; nếu lỗi xác thực thì báo rõ lệnh kiểm tra `agy` ở mục *Kết nối & Tín dụng*.
- **Khởi động lại giữa chừng:** Vì mọi kết quả từng bước lưu xuống `runs/<run_id>/` và SQLite, khi mở lại app hiển thị banner tiếp tục lượt chạy dang dở mới nhất và popover **`Gần đây`** (10 lượt chạy gần nhất) trên thanh tiêu đề để mở lại bất kỳ lượt cũ nào mà không tốn lại credit cho các cảnh đã đạt.

---

## 6. Các quyết định kỹ thuật mặc định (Builder's Calls) & Phần để kỹ sư chủ động

### Các quyết định kỹ thuật mặc định (có thể điều chỉnh nếu bạn muốn)
| Hạng mục | Quyết định mặc định | Lý do |
|---|---|---|
| **Số cảnh & độ dài video** | 4–5 cảnh (tối đa 6 cảnh), tổng 15–22 giây | Đúng chuẩn nhịp TikTok Affiliate ngắn, tối ưu thời gian render và tiết kiệm credit Google Flow |
| **Giọng đọc & nhịp đồng bộ** | **Chạy `edge-tts` trước** (`vi-VN-HoaiMyNeural` / `vi-VN-NamMinhNeural`), lấy thời lượng thật làm `--duration` cho `omni-1.2` (giới hạn ≤ 7.5s/cảnh với `veo-lite` 8s); ưu tiên góc **B-roll / tay cầm sản phẩm không mấp máy môi** | Đảm bảo chất giọng tiếng Việt đồng nhất, không cắt cụt thoại và không lệch khẩu hình lip-sync *(chế độ trộn tiếng talking-head từ Flow chuyển sang v2)* |
| **Nhạc nền (BGM)** | Mặc định **Không chèn BGM gốc** (giọng đọc sạch để người dùng tự chọn nhạc thương mại an toàn trong TikTok; tùy chọn chọn file miễn bản quyền trong `data/bgm/`) | Tránh tuyệt đối gậy bản quyền âm thanh thương mại của TikTok Shop và không phụ thuộc bước tách stem |
| **Ngôn ngữ video nguồn & bám sự thật** | Hỗ trợ video nguồn tiếng Việt, ngoại ngữ hoặc không lời → đầu ra luôn là tiếng Việt; kịch bản **chỉ bám vào nhãn thật + ghi chú người dùng**, không bịa giá hay sao chép cam kết từ video gốc | An toàn chính sách quảng cáo và dùng được cả khi thay ảnh sản phẩm mới |
| **Giới hạn tự sửa & cổng kiểm duyệt** | Tối đa `2` lần retry/frame (`nano3`) → trượt thì dừng cứng Bước 3; tối đa `1` lần retry/clip (`omni-1.2`/`veo-lite`) có chạy lại QA2 → trượt chính sách cứng thì khóa nút Xuất | Bảo vệ credit Google Flow và ngăn lọt video vi phạm chính sách TikTok |
| **Hàng đợi & đa profile `gflow-cli`** | Tuần tự `1` job/profile Chrome; **1 lượt chạy gắn cố định 1 profile** (`runs.profile_name`); đa profile chạy song song nhiều lượt khác nhau | Tránh lỗi xung đột Playwright profile và đảm bảo `project_id` luôn thuộc đúng tài khoản |
| **Nút `Áp dụng vào Bước 1`** | Ghim `trend_formula_id` dạng chip ở Bước 1 (vẫn dùng link TikTok để lấy sản phẩm & pha nhịp cắt; cho phép bỏ trống link khi đã đính kèm ảnh sản phẩm riêng) | Giữ đúng trải nghiệm 1 link và mở đường tái sử dụng công thức xu hướng không cần tìm lại video mẫu |
| **Nhân vật trên host `flow.google.com`** | Lưu và truyền toàn bộ qua file cục bộ (`--ref /abs/path/...`), không phụ thuộc UUID entity hay `@Name` | Hoạt động ổn định trên cả hai host `flow.google.com` và `labs.google` |
| **Phân tích video `rea-video`** | Tùy chọn (optional) trong `setup.sh`; mặc định luôn có fallback tách cảnh bằng `ffmpeg` (`scdet`) + contact sheet | Giảm rào cản cài đặt ban đầu nhưng vẫn mở rộng sâu được khi có `rea-video` |
| **Tài liệu G-Labs Studio cũ** | Chuyển vào `docs/legacy-glabs/` khi bắt đầu code | Giữ thư mục gốc repo sạch gọn cho mã nguồn ứng dụng mới mà vẫn lưu lịch sử tham khảo |

### Phần để kỹ sư triển khai chủ động quyết định
- Chi tiết tên endpoint REST/SSE của FastAPI và lược đồ migration SQLite.
- Cấu trúc component React/TypeScript, state store và animation chuyển Step.
- Thông số mặc định font/cỡ chữ/viền của file phụ đề `.ass` (miễn dễ đọc trên nền sáng/tối và nằm trên vùng an toàn 22% đáy màn hình).
- Bộ mock fixtures và unit/integration test cho `prompt_compiler`, `gflow_runner` queue, `qa_auditor` JSON parser và `assembler` (`ffmpeg`).

---

## 7. Quyết định đã chốt khi kích hoạt triển khai tự động (Final Rulings)

1. **Chế độ nhân vật mặc định (`Nhân vật: Tự động`):** Chốt mặc định **`auto_pov` (quay góc tay cầm / POV cận sản phẩm, giấu mặt)** để an toàn tuyệt đối bản quyền gương mặt thật và tiết kiệm credit `nano3`; đồng thời vẫn cung cấp sẵn tùy chọn **`auto_synth` (tự sinh 1 gương mặt AI mới riêng cho lượt chạy)** bên cạnh các nhân vật đã lưu trong `Kho Nhân Vật`.
2. **Khi đính kèm 1–4 ảnh sản phẩm riêng ở Bước 1:** Hỗ trợ **cả hai** mục đích (ảnh nét hơn của cùng sản phẩm lẫn mượn kịch bản quay cho sản phẩm khác): `product_lock.py` luôn khóa cứng theo ảnh sản phẩm đã tải lên (chỉ lấy nhịp cắt/hook từ video gốc), và giao diện Bước 1 tự hiện thêm ô ngắn **`Tên / điểm nổi bật SP`** khi người dùng đính kèm ảnh.
