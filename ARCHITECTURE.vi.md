# Tài liệu Kỹ thuật & Kiến trúc Hệ thống — G-Labs Studio

Tài liệu này mô tả trực quan cách toàn bộ hệ sinh thái **G-Labs Studio** (ứng dụng desktop + công cụ hậu kỳ cục bộ + API/MCP Server + tiện ích trình duyệt **Auth Helper**) vận hành từ đầu đến cuối, giúp lập trình viên, người tích hợp (n8n, Make, AI Agent) và chủ sở hữu hệ thống dễ dàng nắm bắt luồng dữ liệu, cơ chế điều phối tài khoản và ranh giới bảo mật.

> **Tài liệu liên quan:** [README.md](README.md) · [WEBHOOK_INTEGRATION.vi.md](WEBHOOK_INTEGRATION.vi.md) · [WORKFLOW_JSON_SPEC.md](WORKFLOW_JSON_SPEC.md) · [G-Labs_Studio_Auth_Helper.zip](G-Labs_Studio_Auth_Helper.zip)

---

## 1. Tổng quan hệ thống & Kiến trúc 4 tầng

Hãy hình dung **G-Labs Studio** giống như một **xưởng sản xuất ảnh/video AI tự động đặt ngay trên máy cá nhân**:

1. **Cửa giao tiếp phía trước (`127.0.0.1:8765`):** Nhận yêu cầu từ giao diện desktop, AI Agent (qua giao thức **MCP**), các công cụ tự động hóa như n8n/Make/script (qua **REST `/api/*`**), hoặc thư viện chuẩn OpenAI (qua **`/v1/*`**).
2. **Bộ não điều phối ở giữa:** Xếp hàng tác vụ, chia tải theo số tài khoản AI đang bật, quản lý kho nhân vật (`@tên`), tái sử dụng cache upload, tự nhờ LLM sửa prompt khi bị bộ lọc từ chối, định tuyến qua kho proxy và chạy hậu kỳ cục bộ (gỡ logo Gemini ✦, nâng cấp ảnh bằng Real-ESRGAN, cắt/ghép video bằng FFmpeg).
3. **Cầu nối trình duyệt (`127.0.0.1:18923`):** Phối hợp với tiện ích Chrome **G-Labs Studio - Auth Helper** (Manifest V3, `v9.0.22`) để xác thực Google Flow và chạy các tác vụ Grok Imagine thông qua tab `grok.com` đã đăng nhập.
4. **Các nền tảng AI đám mây:** Thực thi sinh ảnh/video thực tế trên tài khoản của người dùng (Google Flow, Google Vids, Google Pics, OpenAI GPT Image, Meta Vibes, Meta Muse, Dreamina, Grok Imagine).

```mermaid
flowchart TB
    subgraph Clients["1. Tầng Giao tiếp & Tự động hóa"]
        UI["Desktop UI (G-Labs Studio)"]
        MCPClient["AI Agents (Claude Code, Cursor, Codex, Antigravity)"]
        RestClient["Scripts & Automation (n8n, Make, Python, PowerShell)"]
        OaiClient["OpenAI SDK & Tool tương thích (/v1)"]
    end

    subgraph Core["2. Tầng Điều phối G-Labs Studio (Port 8765 & 18923)"]
        Gateway["API & MCP Gateway (127.0.0.1:8765)"]
        Scheduler["Task Queue & Account Scheduler"]
        CharCache["Kho Nhân vật (@tag) & Upload Cache"]
        PromptFix["LLM Prompt Auto-Fixer"]
        ProxyPool["Kho Proxy (HTTP / HTTPS / SOCKS5)"]
        MediaEngine["Hậu kỳ cục bộ (FFmpeg, Real-ESRGAN, Xóa logo Gemini)"]
        SyncBridge["Sync Bridge Server (127.0.0.1:18923)"]
    end

    subgraph Browser["3. Tầng Trình duyệt - Chrome Extension Auth Helper v9.0.22"]
        SW["background.js (Service Worker)"]
        Popup["popup.html / popup.js (Bảng trạng thái)"]
        FlowCS["content.js + content_interceptor.js (flow.google.com)"]
        GrokCS["content_grok.js (grok.com)"]
    end

    subgraph Providers["4. Tầng Nền tảng AI Đám mây"]
        Flow["Google Flow (Nano Banana / Veo 3.1 / Omni Flash)"]
        GWorkspace["Google Vids & Google Pics"]
        OpenAI["OpenAI GPT Image"]
        Meta["Meta Vibes & Meta Muse"]
        Dreamina["Dreamina (CapCut)"]
        Grok["Grok Imagine (grok.com)"]
    end

    UI --> Scheduler
    MCPClient -->|"POST /mcp (JSON-RPC)"| Gateway
    RestClient -->|"POST /api/* (X-API-Key)"| Gateway
    OaiClient -->|"POST /v1/* (Bearer)"| Gateway

    Gateway --> Scheduler
    Scheduler --> CharCache
    Scheduler --> PromptFix
    Scheduler --> ProxyPool
    Scheduler --> MediaEngine
    Scheduler --> SyncBridge

    ProxyPool --> Flow
    ProxyPool --> GWorkspace
    ProxyPool --> OpenAI
    ProxyPool --> Meta
    ProxyPool --> Dreamina

    SyncBridge <-->|"HTTP Polling (/sync/*, XOR 0x5A)"| SW
    Popup <-->|"chrome.runtime.sendMessage"| SW
    SW <-->|"executeScript / ping"| FlowCS
    SW <-->|"executeScript + taskToken"| GrokCS
    FlowCS --> Flow
    GrokCS --> Grok
```

### So sánh 3 cổng tự động hóa trên `127.0.0.1:8765`

| Cổng giao tiếp | Định dạng & xác thực | Kiểu phản hồi | Đối tượng phù hợp |
|---|---|---|---|
| **REST API (`/api/*`)** | JSON; `X-API-Key` hoặc `Authorization: Bearer` (trừ `/api/health`, `/api/files/*`) | Bất đồng bộ: nhận `HTTP 202` + `task_id` → hỏi `/api/status/{task_id}` → tải file từ `/api/files/*` | n8n, Make, Python, PowerShell, script lô lớn, cần đủ mọi tùy chọn nâng cao |
| **OpenAI-compatible (`/v1/*`)** | JSON hoặc multipart; `Authorization: Bearer` hoặc `X-API-Key` | `/v1/images/*` giữ kết nối chờ xong (tối đa `wait` giây, mặc định 600s); `/v1/videos` trả object trạng thái bất đồng bộ | Ứng dụng dùng sẵn OpenAI SDK (`openai` Python/JS), LiteLLM, Open WebUI |
| **MCP Server (`/mcp`)** | JSON-RPC Streamable HTTP (không cần bắt tay); `Bearer` hoặc `X-API-Key` | 16 công cụ (9 công cụ tạo/tra cứu/dừng task + 7 công cụ Kho proxy); chờ tối đa **50 giây** mỗi lần gọi | AI Agent (Claude Code, Cursor, Codex, Antigravity) điều khiển trực tiếp |

> **Lưu ý về mã nguồn:** Repository này chứa tài liệu tích hợp, đặc tả workflow JSON và gói Chrome Extension [G-Labs_Studio_Auth_Helper.zip](G-Labs_Studio_Auth_Helper.zip). Phần lõi ứng dụng desktop G-Labs Studio là binary phát hành riêng ngoài repo; các mô hình dữ liệu và luồng nội bộ trong tài liệu này được tổng hợp trung thực từ đặc tả chính thức trong [WEBHOOK_INTEGRATION.vi.md](WEBHOOK_INTEGRATION.vi.md), [WORKFLOW_JSON_SPEC.md](WORKFLOW_JSON_SPEC.md) và mã nguồn extension.

---

## 2. Mô hình dữ liệu & Sơ đồ quan hệ thực thể (ERD)

Dữ liệu cục bộ của G-Labs Studio được tổ chức ở 3 khu vực:

- **Cấu hình, phiên đăng nhập, danh sách tài khoản, kho nhân vật và kho proxy:**
  - Windows: `%APPDATA%\G-Labs Studio`
  - macOS: `~/Library/Application Support/G-Labs Studio`
- **Tệp media đầu ra (ảnh/video đã hậu kỳ):** `Documents/G-Labs Studio/output` (chia thư mục con theo từng trang/lượt chạy).
- **Trạng thái hàng đợi tác vụ (in-memory registry):** Máy chủ Webhook giữ lại **200 task đã hoàn thành/lỗi gần nhất**; các task cũ hơn sẽ bị dọn và trả `404` khi truy vấn.

```mermaid
erDiagram
    LICENSE_SESSION {
        string account_email PK "Email dang nhap G-Labs"
        string plan_tier "BASIC PLUS MAX TEAM"
        int device_limit "So thiet bi dong thoi"
        int threads_per_account "So luong moi tai khoan"
    }

    PROVIDER_ACCOUNT {
        string account_id PK "Dinh danh tai khoan"
        string provider "flow google grok meta muse dreamina openai"
        string account_name "Email hoac ten hien thi"
        string tier "PRO ULTRA PAID"
        bool usable "Trang thai san sang"
        string disable_reason "disabled quota expired limited"
        bool image_enabled "Bat cho tac vu anh"
        bool video_enabled "Bat cho tac vu video"
        int running_jobs "So tac vu dang chay"
        string proxy_id FK "Proxy gan kem neu co"
    }

    PROXY_ENTRY {
        string proxy_id PK "Ma proxy 12 hex"
        string name "Ten goi nho"
        string protocol "http https socks5 socks4"
        string host "Dia chi IP hoac domain"
        int port "Cong ket noi"
        bool has_auth "Co user pass khong"
        string country "Ma quoc gia"
        bool check_ok "Ket qua kiem tra gan nhat"
    }

    CHARACTER_PROFILE {
        string character_id PK "UUID nhan vat"
        string name UK "Ten duy nhat dung lam tag"
        string local_image_path "Ban sao anh tren dia"
        string voice_preset_id "Giong Flow co san"
        bool has_custom_voice "Co giong tuy chinh khong"
        string personality_notes "Ghi chu dien mao tinh cach"
    }

    UPLOAD_CACHE {
        string cache_key PK "file_path hoac content_hash"
        string provider "flow hoac grok"
        string account_id FK "Tai khoan so huu cache"
        string remote_media_ref "ID media tren may chu AI"
        float uploaded_at "Thoi diem upload unix"
    }

    GENERATION_TASK {
        string task_id PK "Chuoi hex 8 ky tu"
        string task_type "image video grok vibes openai upscale preupload"
        string status "pending running completed failed"
        string model_id "VD flow/veo_31_lite"
        string prompt "Prompt goc nguoi dung gui"
        string final_prompt "Prompt sau auto_fix neu co"
        string pinned_account FK "Tai khoan chi dinh neu co"
        int error_code "Ma loi so nguyen"
        float created_at "Unix timestamp tao"
        float completed_at "Unix timestamp xong"
    }

    GENERATED_FILE {
        string filename PK "Ten tep trong output"
        string task_id FK "Tac vu tao ra tep"
        string local_path "Duong dan tuyet doi"
        string download_url "URL /api/files/..."
        string media_type "image hoac video"
        bool logo_removed "Da go watermark Gemini"
    }

    WORKFLOW_GRAPH {
        string workflow_file PK "Ten tep .json"
        json groups_meta "Thong tin nhom truc quan"
    }

    WORKFLOW_NODE {
        int array_index PK "Vi tri 0-based trong nodes"
        int node_id "ID duy nhat cua node"
        string workflow_file FK "Tep workflow chua node"
        string node_type "16 loai node hop le"
        json inputs_sockets "Danh sach nhan cong vao"
        json outputs_sockets "Danh sach nhan cong ra"
        json widget_values "Cau hinh model ratio mode"
        bool disabled "Tat node khi chay"
    }

    WORKFLOW_EDGE {
        int edge_index PK "Thu tu canh"
        string workflow_file FK "Tep workflow chua canh"
        int start_node FK "Chi so 0-based node nguon"
        int start_socket "Chi so cong ra"
        int end_node FK "Chi so 0-based node dich"
        int end_socket "Chi so cong vao"
    }

    LICENSE_SESSION ||--o{ PROVIDER_ACCOUNT : "cap quyen va gioi han luong"
    PROXY_ENTRY |o--o{ PROVIDER_ACCOUNT : "dinh tuyen IP rieng"
    PROVIDER_ACCOUNT ||--o{ UPLOAD_CACHE : "luu media da upload"
    CHARACTER_PROFILE ||--o{ UPLOAD_CACHE : "preupload anh nhan vat"
    PROVIDER_ACCOUNT |o--o{ GENERATION_TASK : "thuc thi tac vu"
    CHARACTER_PROFILE }o--o{ GENERATION_TASK : "chen tham chieu qua tag"
    GENERATION_TASK ||--o{ GENERATED_FILE : "sinh tep ket qua"
    WORKFLOW_GRAPH ||--|{ WORKFLOW_NODE : "gom cac node"
    WORKFLOW_GRAPH ||--o{ WORKFLOW_EDGE : "gom cac ket noi"
    WORKFLOW_NODE ||--o{ WORKFLOW_EDGE : "truyen du lieu qua socket"
```

### Giải thích nhanh các mối quan hệ quan trọng

- **Một tài khoản Google dùng chung cho Flow / Vids / Pics:** Khi gán proxy cho `provider: "google"`, cả Google Flow, Google Vids và Google Pics trên tài khoản đó đều đi qua cùng một IP proxy để tránh lệch vị trí gây khóa phiên.
- **Bảo mật mật khẩu Proxy:** `GET /api/proxies` không bao giờ trả về `user`/`pass`; mọi thao tác sửa/xóa/gán đều dùng mã `proxy_id` (12 ký tự hex).
- **Cơ chế khóa `UPLOAD_CACHE` khác nhau theo nền tảng:** Flow lưu cache theo **đường dẫn file cục bộ** (`{"path": "..."}`), vì vậy gửi base64 khi preupload cho `flow` sẽ bị từ chối (`400 BASE64_NOT_CACHEABLE`); ngược lại, Grok lưu cache theo **nội dung file** (hash) nên dùng được cả base64 lẫn `path`.
- **Liên kết dây `WORKFLOW_EDGE`:** Mọi cạnh nối trong file `.json` trỏ tới **chỉ số mảng 0-based (`array_index`)** trong `nodes[]`, không trỏ tới `node_id`.

---

## 3. Vòng đời Task, Điều phối Đa tài khoản & Xử lý Tham chiếu

### 3.1 Biểu đồ trạng thái vòng đời tác vụ (`GENERATION_TASK`)

```mermaid
stateDiagram-v2
    state "Yêu cầu HTTP POST" as Ingress
    state "Từ chối đồng bộ (400 / 401 / 403 / 413)" as Rejected
    state "pending - Chờ slot tài khoản & độ trễ" as Pending
    state "running - Chuẩn bị ảnh & gửi tới nền tảng AI" as Running
    state "LLM Auto-Fix Prompt (tối đa 2 lần)" as AutoFix
    state "Đổi tài khoản / Model Fallback" as Failover
    state "Hậu kỳ cục bộ (Xóa logo Gemini / Upscale)" as PostProcess
    state "completed - Sẵn sàng tải /api/files/*" as Completed
    state "failed - Lưu error_code & error_detail" as Failed

    [*] --> Ingress
    Ingress --> Rejected : Sai API key, thiếu gói MAX, vượt 50MB
    Ingress --> Pending : Hợp lệ - Trả HTTP 202 kèm task_id

    Pending --> Running : Có slot trống & hết thời gian nghỉ ngẫu nhiên
    Pending --> Failed : Quá thời gian chờ slot (503 NO_FREE_SLOT)
    Pending --> Failed : Client gọi POST /api/stop (499 STOPPED_BY_CLIENT)

    Running --> AutoFix : Bị chặn chính sách prompt & auto_fix_prompt = true
    AutoFix --> Running : Viết lại final_prompt thành công
    AutoFix --> Failed : Hết 2 lần thử hoặc lỗi do ảnh tham chiếu

    Running --> Failover : Lỗi 429 hết quota hoặc token hết hạn
    Failover --> Running : Chuyển tài khoản khác hoặc đổi model dự phòng Flow
    Failover --> Failed : Tài khoản bị ghim (409) hoặc mọi tài khoản đều lỗi

    Running --> PostProcess : Nền tảng AI trả về media thô
    Running --> Failed : Watchdog timeout hoặc lỗi 5xx / 400
    Running --> Failed : Client gọi POST /api/stop (499 STOPPED_BY_CLIENT)

    PostProcess --> Completed : Ghi file vào output & đăng ký URL tải
    Completed --> [*]
    Failed --> [*]
```

### 3.2 Quy tắc điều phối song song & 3 cách gắn ảnh tham chiếu

```mermaid
flowchart TD
    Req["Request tạo nội dung vào Scheduler"] --> IsUpscale{"Endpoint là /api/upscale?"}
    IsUpscale -->|"Có"| LocalGPU["Hàng đợi 1 GPU cục bộ (chạy tuần tự 1 task/lần)"]
    IsUpscale -->|"Không"| AccountCheck{"Có gửi trường account?"}

    AccountCheck -->|"Có (Ghim tài khoản)"| Pinned["Chỉ chạy trên đúng tài khoản & proxy đó (lỗi trả 409 PINNED_ACCOUNT_UNAVAILABLE)"]
    AccountCheck -->|"Không (Tự động)"| Pool["Tính trần song song = Số tài khoản dùng được × Số luồng/tài khoản (mặc định MAX: 5, Grok: 4)"]

    Pinned --> Delay["Áp độ trễ ngẫu nhiên theo từng nền tảng (2-3s đến 90-120s)"]
    Pool --> Delay

    Delay --> RefBind{"Cơ chế gắn ảnh (reference_binding)"}
    RefBind -->|"tag (Flow, Vids, Dreamina)"| TagMode["Khớp @tên không phân biệt hoa thường từ name/tên file & kho Nhân vật"]
    RefBind -->|"position (Pics, Muse, Grok, OpenAI)"| PosMode["Truyền ảnh theo đúng thứ tự mảng reference_images"]
    RefBind -->|"named (Meta Vibes)"| NamedMode["Gắn cố định theo tên trường: character_image, scene_image, style_image, start_image, end_image"]

    TagMode --> CacheHit{"Trúng UPLOAD_CACHE?"}
    PosMode --> CacheHit
    NamedMode --> CacheHit
    CacheHit -->|"Có"| Reuse["Dùng lại remote_media_ref (tiết kiệm băng thông & captcha)"]
    CacheHit -->|"Chưa"| Upload["Upload ảnh qua proxy tài khoản & ghi cache"]
    Reuse --> Execute["Gửi lệnh tạo tới nền tảng AI"]
    Upload --> Execute
```

---

## 4. Sequence Flows — Luồng tương tác chi tiết theo thời gian

### 4.1 Luồng gọi API / MCP / OpenAI SDK (`127.0.0.1:8765`)

```mermaid
sequenceDiagram
    autonumber
    participant Client as "AI Agent / n8n / Script"
    participant API as "Webhook & MCP Server (:8765)"
    participant Sched as "Task Queue & Account Scheduler"
    participant Store as "Kho Nhân vật / Cache / LLM"
    participant Cloud as "Nền tảng AI & Hậu kỳ cục bộ"

    Client->>API: GET /api/health (không cần key)
    API-->>Client: 200 OK (status: ok, pending/running)
    Client->>API: GET /api/models & GET /api/accounts (X-API-Key / Bearer)
    API-->>Client: Danh mục model khả dụng & max_concurrent từng nền tảng

    Client->>API: POST /api/image/generate (prompt có "@Luna", use_characters: true)
    API->>Sched: Xác thực key, gói MAX, trần 50MB → tạo task_id
    API-->>Client: 202 Accepted (task_id, poll_url: /api/status/{id})

    par Xử lý bất đồng bộ ở nền
        Sched->>Store: Tra cứu @Luna trong CHARACTER_PROFILE & kiểm tra UPLOAD_CACHE
        Store-->>Sched: Ảnh/entity @Luna + remote_media_ref (nếu trúng cache)
        Sched->>Cloud: Gửi request qua tài khoản & proxy còn slot trống
        opt Bị từ chối vì chính sách prompt (auto_fix_prompt = true)
            Cloud-->>Sched: Lỗi kiểm duyệt prompt
            Sched->>Store: Nhờ LLM Assistant viết lại prompt (tối đa 2 lần)
            Store-->>Sched: final_prompt an toàn hơn
            Sched->>Cloud: Gửi lại request
        end
        Cloud-->>Sched: Ảnh/video thô
        Sched->>Cloud: Gỡ logo Gemini ✦ + Upscale (nếu yêu cầu) & lưu vào output/
    and Client hỏi trạng thái định kỳ (mỗi 3-5 giây)
        loop Chưa hoàn thành
            Client->>API: GET /api/status/{task_id}
            API-->>Client: status: pending / running (kèm progress nếu preupload)
        end
    end

    Client->>API: GET /api/status/{task_id}
    API-->>Client: 200 OK (status: completed, results: URL /api/files/...)
    Client->>API: GET /api/files/{filename} (không cần key)
    API-->>Client: Dữ liệu ảnh / video nhị phân
```

> **Khác biệt ở `/v1/images/*` và `/mcp`:** Máy chủ tự giữ kết nối thực hiện vòng lặp chờ nội bộ thay cho client (`/v1/images/*` tối đa `wait` giây; `/mcp` tối đa 50 giây/lượt gọi) rồi trả luôn đường dẫn file (và ảnh preview thu nhỏ với MCP).

### 4.2 Luồng cầu nối Chrome Extension Auth Helper `v9.0.22` (`127.0.0.1:18923`)

Biểu đồ này mô tả cách **G-Labs Studio** phối hợp với gói [G-Labs_Studio_Auth_Helper.zip](G-Labs_Studio_Auth_Helper.zip) sau các bản vá bảo mật `v9.0.22`:

```mermaid
sequenceDiagram
    autonumber
    participant App as "G-Labs Studio (:18923)"
    participant SW as "background.js (Service Worker)"
    participant FlowTab as "Tab flow.google.com (MAIN)"
    participant GrokCS as "content_grok.js (Isolated)"
    participant GrokTab as "Tab grok.com/imagine (MAIN)"

    SW->>App: GET /sync/config (header X-Ext-Id)
    App-->>SW: recaptcha_url, recaptcha_script_url, site_key
    Note over SW: _validateCanvasUrl() chỉ nhận HTTPS (flow.google.com, labs.google, vids.google.com, docs.google.com/videos*)

    loop Chu kỳ 1.5 giây (_syncFonts)
        SW->>App: GET /sync/theme (X-Tab-Status, X-Grok-Tab-Status, X-Ext-Id)
        App-->>SW: Payload mã hóa hex XOR 0x5A (d)
        Note over SW: Giải mã lệnh - 1=xóa cookie an toàn, 2=mở lại tab, 3=delay kẹp 0..30s, 4=reload tab

        alt Nhánh A: Có yêu cầu xác thực Flow (data.r)
            SW->>FlowTab: _flowInjectGrecaptcha (Trusted Types hẹp glabs-recaptcha-url)
            SW->>FlowTab: _resolveWidget() trong MAIN world
            FlowTab-->>SW: Kết quả token / error
            SW->>App: POST /sync/render (hex XOR 0x5A)
        else Nhánh B: Có tác vụ Grok Imagine (data.g == 1)
            SW->>App: GET /sync/grok-poll-task
            App-->>SW: task (get_creds / gfetch / gws / force_refresh_session)
            alt gfetch không stream (json / text / arrayBuffer / status)
                Note over SW: Kiểm tra URL qua _normalizeGrokHttpUrl(), lọc header chống CRLF, chặn __proto__ trong _warmFtCtx()
                SW->>GrokTab: executeScript(fetch)
                GrokTab-->>SW: Trả kết quả TRỰC TIẾP (không dùng postMessage)
                SW->>App: POST /sync/grok-event
            else gfetch stream hoặc gws WebSocket (wss://)
                Note over SW: Sinh taskToken CSPRNG dùng 1 lần, lưu vào _activeFtTasks[taskId]
                SW->>GrokTab: executeScript(fetch stream / WebSocket)
                GrokTab->>GrokCS: postMessage (targetOrigin: https://grok.com, taskToken)
                Note over GrokCS: Kiểm tra origin, event allowlist, dựng object mới (loại bỏ type / tabId lạ)
                GrokCS->>SW: chrome.runtime.sendMessage(sanitizedMsg)
                Note over SW: Kiểm tra sender.id, tabId & timing-safe taskToken
                SW->>App: POST /sync/grok-event (chunk / done / error)
            end
        end
    end
```

---

## 5. Hệ thống Đồ thị Node Workflow (DAG Pipeline)

Trang **Workflow** cho phép ghép nối 16 loại node thành dây chuyền sản xuất tự động (lưu/nạp bằng tệp `.json` theo [WORKFLOW_JSON_SPEC.md](WORKFLOW_JSON_SPEC.md)).

### 5.1 Phân loại 16 node thành 4 nhóm vai trò

| Nhóm vai trò | Các loại node (`type`) | Dữ liệu đầu ra | Chức năng chính |
|---|---|---|---|
| **1. Nguồn Prompt** | `prompt`, `batch_prompt`, `prompt_writer` | `string` | Nhập 1 prompt, danh sách nhiều prompt (chạy lặp từng dòng), hoặc nhờ LLM viết prompt từ ý tưởng + tối đa 10 ảnh tham chiếu |
| **2. Nguồn Media** | `reference`, `batch_loader` | `image` | Đọc 1 ảnh cố định hoặc lặp toàn bộ ảnh trong một thư mục cục bộ |
| **3. Trình tạo AI** | `generate` (Flow Ảnh), `pics` (Google Pics), `openai` (GPT Image), `video_generate` (Veo/Omni), `vids` (Google Vids), `grok`, `meta`, `dreamina`, `muse` | `image`, `video`, hoặc `any` (tùy `mode`) | Gọi các mô hình tạo ảnh/video; socket vào `0` luôn là **Prompt**, các socket `1+` là ảnh tham chiếu / khung đầu / khung cuối |
| **4. Hậu kỳ cục bộ** | `frame_extract`, `render` | `image` / `video` | Tách khung hình cuối của video thành ảnh nối cảnh; dùng **FFmpeg cục bộ** cắt đầu/cuối và ghép 2 clip với hiệu ứng chuyển cảnh (`xfade`) |

### 5.2 Quy tắc nối dây & thực thi đồ thị (DAG)

- **Thứ tự thực thi:** Sắp xếp tô-pô (topological sort) — node đầu nguồn chạy trước, node sau đợi dữ liệu từ node trước. Phát hiện chu trình (cycle) sẽ hủy lượt chạy ngay để tránh lặp vô hạn.
- **Tham chiếu theo chỉ số mảng:** `edges[].start_node` và `edges[].end_node` là vị trí **0-based** trong mảng `nodes[]`, **không** phải trường `node.id`.
- **Kiểm tra kiểu dữ liệu socket:** 4 kiểu gồm `string`, `image`, `video` và `any` (`any` phụ thuộc vào `mode` hiện tại của node).
- **Thẻ thời lượng nhúng trong prompt:** Trên `video_generate`, `vids` và `dreamina`, thẻ `[6s]` / `{6s}` / `<6s>` sẽ ghi đè thời lượng cho riêng dòng prompt đó và được cắt sạch trước khi gửi lên API.

### 5.3 Ví dụ Pipeline sản xuất video nối cảnh hoàn chỉnh

```mermaid
flowchart LR
    BP["batch_prompt (Ý tưởng từng cảnh)"] -->|"string (socket 0)"| PW["prompt_writer (LLM viết prompt chi tiết)"]
    REF["reference (Ảnh nhân vật gốc)"] -->|"image (socket 1)"| PW
    REF -->|"image (socket 1)"| IMG["generate (Flow tạo khung đầu)"]
    PW -->|"string (socket 0)"| IMG
    PW -->|"string (socket 0)"| V1["video_generate (Veo / Omni Clip 1)"]
    IMG -->|"image (Start Image)"| V1
    V1 -->|"video (Clip 1)"| FE["frame_extract (Tách frame cuối)"]
    PW -->|"string (socket 0)"| V2["video_generate (Tạo Clip 2 nối cảnh)"]
    FE -->|"image (Start Image Clip 2)"| V2
    V1 -->|"video (Video A)"| RND["render (FFmpeg cục bộ - cắt & ghép xfade)"]
    V2 -->|"video (Video B)"| RND
```

---

## 6. Kiến trúc Bảo mật & Các chốt kiểm soát ranh giới

Hệ thống áp dụng nhiều lớp bảo vệ tại các ranh giới giữa Internet, mạng LAN, trang web bên thứ ba và máy cục bộ:

| Ranh giới tin cậy | Cơ chế bảo vệ đang áp dụng |
|---|---|
| **Client → Webhook & MCP Server (`:8765`)** | Mặc định chỉ bind `127.0.0.1`. Xác thực bằng `X-API-Key` hoặc `Authorization: Bearer` (token URL-safe 32 byte). Riêng `/mcp` từ chối `403` với `Origin` tên miền web bên ngoài (chỉ cho `localhost`/LAN). Có giới hạn body 50 MB (`/api/stop`: 64 KB) và công tắc khóa quyền sửa Kho proxy. |
| **Lưu ý khi mở ra mạng LAN (`0.0.0.0` / `--allow-http`)** | HTTP thuần không mã hóa TLS nên key và `GET /api/files/{filename}` (không cần key) có thể bị đọc trên mạng không tin cậy. Khuyến nghị giữ `127.0.0.1` kết hợp SSH tunnel, Tailscale hoặc reverse proxy có TLS. |
| **Web page → Extension (`v9.0.22`)** | Thu hẹp `host_permissions` (bỏ `*://*.google.com/*` và `http://localhost/*`). Bổ sung MV3 CSP (`script-src 'self'; object-src 'none'; connect-src http://127.0.0.1:18923;`). Tối giản `web_accessible_resources` (xóa `page_script.js`, ẩn `content_interceptor.js` và `popup.js`). `popup.js` kiểm tra `document.referrer` chỉ cho phép `https://flow.google.com` nhúng iframe. |
| **Chống leo thang đặc quyền qua `postMessage`** | `content_grok.js` chỉ chấp nhận `e.origin === "https://grok.com"`, kiểm tra schema và dựng object mới (cắt bỏ `type`/`tabId` lén chèn). `background.js` kiểm tra `sender.id`, origin, `tabId` và `taskToken` CSPRNG (so sánh thời gian hằng `_timingSafeEqualStr`). Các lệnh đặc quyền (`RESET_LAYOUT`, `TEST_V`, `CHECK_V`, `RELOAD_CANVAS`, `CLEAR_METRICS`) chỉ chấp nhận từ `popup.html`. |
| **Bảo vệ Cookie, SSRF & Trusted Types** | `_validateCanvasUrl` chỉ chấp nhận HTTPS tới các domain canvas hợp lệ. `_clearCanvasCookiesSafely` tuyệt đối không xóa cookie gốc `.google.com` (`SID`) hay `accounts.google.com`. `_renderFtQuery` / `_renderFtStream` chỉ cho phép HTTPS / WSS tới `grok.com` / `x.ai`. Policy Trusted Types `"glabs-recaptcha-url"` chỉ cung cấp `createScriptURL` (không ghi đè policy `"default"`, không mở `createHTML`/`createScript`). |
| **Xử lý đăng xuất & tải file mẫu** | `chrome.cookies.onChanged` tự động xóa `_ftJar`/`_ftCache` khi cookie `sso`/`sso-rw` trên `grok.com` bị gỡ; `_readFtCreds` kiểm tra `_ftAuthOk()` trước khi trả dữ liệu. Mã mẫu Python/PowerShell kiểm tra cùng origin với `BASE`, allowlist đuôi file và làm sạch tên file đích. |
