# FCard Editor: thiết kế hệ thống

Phiên bản 3, 2026-12-03. Thay cho các bản nháp trước.
Đọc cùng: `docs/criteria.md` (tiêu chí, có mã như `D1`, `P3`, `K2`), `DESIGN.md` (bối cảnh, yêu cầu gốc).

Mỗi mục ghi các mã tiêu chí nó đáp ứng trong ngoặc vuông, ví dụ [D1, F4]. Mục 17 là bảng truy vết đầy đủ.

---

## 0. Tóm tắt

FCard là một app Rust, một process, vẽ bằng GPUI qua bộ thư viện `gpui-kit` 0.12 (editor, cây, tab, popup có sẵn).

Kiến trúc theo triết lý **Core + Extras**:
- **Lõi** (`fcard-core`) giữ những thứ mọi tính năng đều cần: dự án, tài liệu (buffer) và việc lưu an toàn, editor, điều hướng, lệnh và khu nút, cài đặt, trạng thái phiên, cấu trúc mã (outline), lỗi (problems), tiến trình con.
- **8 extra** xoay quanh lõi, mỗi extra một crate, không biết đến nhau: `tree`, `java`, `focus`, `panel`, `graph`, `terminal`, `run`, `search`.
- Extra chỉ nói chuyện với lõi qua **4 loại hợp đồng**: lệnh, chỗ đặt view (slot), dịch vụ (trait do lõi định nghĩa) và sự kiện.

Hai quyết định thiết kế quan trọng nhất (giải thích ở mục 2):
1. **Cấu trúc tách khỏi ngữ nghĩa.** Cấu trúc (class, hàm, thuộc tính, vị trí) lấy bằng tree-sitter ngay trong process: tức thì, luôn khớp với buffer, chạy được khi jdtls chưa sẵn sàng hoặc đã chết. Ngữ nghĩa (gợi ý, lỗi, đi tới định nghĩa, đổi tên) lấy từ jdtls. Function focus, panel và graph chỉ cần cấu trúc.
2. **Function focus là bộ lọc hiển thị trên một buffer đầy đủ**, làm bằng folding của editor. jdtls luôn thấy cả tệp, nên gợi ý code không bị mất như ở bản extension.

```
                    ┌───────────────────────── fcard (một process) ─────────────────────────┐
                    │                                                                        │
  Extras            │  tree   focus   panel   graph   search   run   terminal   java        │
  (mỗi cái 1 crate) │    │      │       │       │       │       │       │         │         │
                    │    └──────┴───────┴───────┴───┬───┴───────┴───────┴─────────┘         │
                    │          lệnh · slot · dịch vụ · sự kiện (hợp đồng của lõi)            │
  Lõi               │  fcard-core: Workspace · Documents · Editor host · Navigation ·        │
  (GPUI)            │              Commands/Hub · Settings · State · Outline · Problems      │
                    │                               │                                        │
  Thuần + I/O       │  fcard-logic (thuần, không I/O)      fcard-io (fs, process, LSP, PTY)  │
                    └──────────────────────────────────────────┬──────────────┬──────────────┘
                                                        stdio  │         PTY  │
                                                      jdtls (JVM)     $SHELL · mvn · java
```

---

## 1. Phạm vi

Theo `DESIGN.md` và các quyết định đã chốt:
- **Làm:** sửa code Java có gợi ý; chạy project (Maven hoặc Java không build tool); function focus; graph focus; cây thư mục; terminal; tìm kiếm; setting; các tính năng bổ sung đã duyệt (mục 6 của bản trước, nay nằm trong các extra).
- **Không làm** [X1]: AI, plugin của bên thứ ba, debugger, git, Gradle, refactor ngoài rename, thay thế hàng loạt toàn project, chia đôi editor, minimap, nhiều folder một lúc.
- **Để sau:** IME tiếng Việt [E5], X11 [E3], Go và Rust [K4].

Lưu ý về chữ "extra": đây là **module nội bộ, biên dịch cùng app**, không phải hệ plugin cho người ngoài. Người dùng đã loại "tính năng mở rộng" kiểu marketplace; Core + Extras ở đây là cách tổ chức mã cho linh hoạt.

---

## 2. Triết lý và nguyên tắc thiết kế

| # | Nguyên tắc | Nghĩa là | Vì tiêu chí |
|---|---|---|---|
| N1 | **Core + Extras (microkernel)** | Lõi nhỏ, ổn định, không biết tính năng cụ thể. Tính năng là extra cắm vào qua hợp đồng. Bỏ một extra thì chỉ mất tính năng đó. | K1–K6, M2 |
| N2 | **Module sâu** | Mỗi module có giao diện nhỏ, giấu phần phức tạp (lưu an toàn, đồng bộ LSP, folding) bên trong. Không có lớp chỉ chuyển tiếp lời gọi. | M4 |
| N3 | **Lõi thuần, vỏ làm I/O** (functional core, imperative shell) | Mọi quyết định (đổi vị trí, map range, chọn lệnh Run, đọc stack trace, xếp graph) là hàm thuần trong `fcard-logic`, test không cần cửa sổ. GPUI và I/O chỉ là vỏ. | T1, C1–C6 |
| N4 | **Một chỗ ghi** | Mọi state có thể đổi nằm trong entity GPUI trên main thread. Luồng nền chỉ nhận ảnh chụp bất biến (Rope clone rẻ) và trả kết quả có kèm phiên bản; kết quả cũ hơn state hiện tại thì bỏ. | C3, P1 |
| N5 | **Main thread không chờ** | Không đọc ghi đĩa, không spawn, không parse lớn, không chờ mạng trên main thread. | P1, P2, P9 |
| N6 | **Cấu trúc tách khỏi ngữ nghĩa** | tree-sitter cho cấu trúc (luôn có), jdtls cho ngữ nghĩa (có thì tốt). | P9, F1, C2 |
| N7 | **Suy giảm êm** (fail soft) | Thứ bên ngoài hỏng (jdtls, setting, đĩa, terminal) thì chỉ phần liên quan ngừng; sửa và lưu code luôn còn. | F1–F8, D3 |
| N8 | **Dữ liệu người dùng là thiêng liêng** | Không thao tác nào được làm mất code: ghi nguyên tử, kiểm tra trước khi ghi đè, bản sao khẩn cấp, xóa vào thùng rác, sửa nhiều tệp đi qua buffer. | D1–D7 |
| N9 | **Dùng lại trước, tự viết sau** | Ưu tiên `gpui-kit`, `alacritty_terminal`, `lsp-types`, `tree-sitter-java`, `ripgrep`; chỉ tự viết phần không có (LSP transport, terminal view, logic FCard). | M6 |
| N10 | **Hàng rào bằng máy** | Kiến trúc và luật viết code được trình biên dịch, clippy, cargo-deny, hook và CI ép, không dựa vào trí nhớ của người hay agent. | G1–G13 |
| N11 | **YAGNI có kỷ luật** | Hợp đồng chỉ có phương thức mà Java cần hôm nay. Linh hoạt nằm ở chỗ cắt ranh giới, không ở số tùy chọn. | X2, M3 |

---

## 3. Sự thật đã kiểm chứng (2026-12-03)

Thiết kế dựa trên những điều dưới đây. Mình đã đọc mã nguồn hoặc chạy lệnh để xác nhận, không đoán.

| # | Sự thật | Nguồn | Hệ quả cho thiết kế |
|---|---|---|---|
| V1 | `gpui-kit` 0.12 (Apache-2.0) gom GPUI (`gpui-pre` 0.3.15) + `gpui-component`; nền Linux dùng `wgpu` (Vulkan) và Wayland/X11 | `cargo info`, `cargo tree` | Ghim `gpui-kit = "=0.12.0"`. Máy có Vulkan RADV và đã chạy Zed: GPUI chạy được |
| V2 | Cây phụ thuộc trên Linux: **515 crate**; giấy phép đều cho phép (MIT, Apache, BSD, ISC, Zlib, Unicode-3.0, BSL-1.0), chỉ `option-ext` là MPL-2.0 (đi qua `dirs`); `self_cell` có Apache làm lựa chọn | `cargo metadata` | `deny.toml` cho phép các giấy phép này; MPL chỉ là ngoại lệ có tên [L1] |
| V3 | Không có HTTP client nào trong cây (`gpui-pre-http-client` chỉ là trait); không có tokio | `cargo tree` | **Sai (M0):** `gpui-kit-assets` kéo `gpui-pre-reqwest` (fork reqwest) và `tokio`. `deny.toml` chỉ cho phép chúng qua đúng đường đó (`wrappers`); thêm mới vẫn bị chặn |
| V4 | Editor có trait `CompletionProvider`, `HoverProvider`, `DefinitionProvider`, `CodeActionProvider`, `DiagnosticSet`, tìm/thay, và hook `ShowDocumentHandler` để chặn "đi tới định nghĩa" | mã `gpui-base` | Chỉ cần cài trait; điều hướng đi qua lõi |
| V5 | Folding: một fold **luôn giữ dòng đầu và dòng cuối** hiển thị, chỉ ẩn phần giữa; fold phải nằm trong danh sách "candidate"; **sửa chạm vào vùng fold thì fold bị xóa**; fold sau vùng sửa được dời theo | `fold_map.rs` | Function focus phải tự đặt candidate, và **đặt lại fold sau mỗi lần sửa** (mục 6.3). Dòng 0 (thường là `package`) luôn hiện |
| V6 | `Position.character` của editor đếm **theo ký tự Unicode**, không theo UTF-16; offset nội bộ là **byte** | `rope_ext.rs` + test trong đó | Không bao giờ đưa `Position` của LSP thẳng vào editor; đổi qua một module duy nhất [C1] |
| V7 | jdtls 1.63 (bản kèm `redhat.java`) **không thương lượng** `positionEncoding`: chỉ UTF-16 | quét lớp trong jar | Đổi UTF-16 ↔ byte là bắt buộc |
| V8 | Editor gọi `CompletionProvider::completions()` **đồng bộ trong lúc xử lý phím**, còn sự kiện sửa (`InputEditsEvent`) được phát qua hàng đợi sau đó | `completions.rs`, `state.rs` | Request gợi ý phải gửi sau khi `didChange` đã đi (mục 6.2) [C3] |
| V9 | Editor giữ nguyên CRLF (con trỏ coi `\r\n` là một xuống dòng) và giữ BOM trong văn bản | test trong `state.rs` | Bỏ BOM khi mở, thêm lại khi lưu; giữ CRLF [D6] |
| V10 | `alacritty_terminal` 0.26 có sẵn PTY (`tty::new`), vòng đọc (`EventLoop`), lưới (`Term`); con của PTY chạy `setsid` (nhóm tiến trình riêng); khi drop thì gửi SIGHUP | mã nguồn | Stop = gửi tín hiệu cho cả nhóm; dọn dẹp chắc chắn [F6] |
| V11 | Crate terminal cho GPUI có sẵn (`gpui-terminal`, MIT/Apache) dùng `gpui` 0.2.2, **không dùng chung** được với `gpui-pre`; nó dài ~5.000 dòng | `cargo info`, `wc` | Tự viết view terminal, chép có ghi nguồn; đây là phần việc lớn nhất (ước lượng 2.500–4.000 dòng) |
| V12 | Máy: Rust 1.99 (+nightly), `make`, `gh`, `git`, `rg`, `mvn`; **chưa có** `just`, `cargo-deny`, `cargo-llvm-cov`, `cargo-nextest`, `cargo-fuzz`; `max_user_watches` = 524.288 | `command -v`, `/proc` | Cổng kiểm tra dùng `make`; cài các công cụ cargo ở bước hạ tầng. **M0:** `gpui-pre` 0.3.15 dùng API chưa ổn định trên 1.99 (`DropGuard`, `str::trim_prefix`), nên ghim `nightly-2026-10-04` ở `rust-toolchain.toml` **gốc repo** (rustup tìm theo thư mục hiện tại, không theo `--manifest-path`) |
| V13 | jdtls kèm JRE 25 và cấu hình `config_linux`; VS Code chạy nó với `-XX:GCTimeRatio=4 -XX:AdaptiveSizePolicyWeight=90` | thư mục extension | Dùng lại bản này, cùng cờ JVM [I3, R4] |

---

## 4. Kiến trúc tổng thể

### 4.1 Các crate và hướng phụ thuộc [M1, K2, G3]

```
fcard-app  (binary `fcard`: chỉ ghép lõi + danh sách extra, gọi run)
   │
   ├──► fcard-extra-tree ─┐
   ├──► fcard-extra-java ─┤
   ├──► fcard-extra-focus ┤
   ├──► fcard-extra-panel ┤      mỗi extra chỉ phụ thuộc lõi
   ├──► fcard-extra-graph ┼────► fcard-core ──► fcard-io ──► fcard-logic
   ├──► fcard-extra-search┤        (GPUI)       (không GPUI)  (thuần)
   ├──► fcard-extra-run ──┤
   └──► fcard-extra-terminal┘
```

| Crate | Được dùng | Cấm | Ép bằng |
|---|---|---|---|
| `fcard-logic` | `ropey`, `tree-sitter`, `tree-sitter-java`, `serde`, `serde_json`, `regex` | GPUI, I/O (`std::fs`, `std::process`, `std::net`, `std::env`), luồng | cargo-deny `wrappers`; clippy `disallowed-methods` |
| `fcard-io` | `fcard-logic`, `notify`, `trash`, `alacritty_terminal`, `lsp-types`, `rustix` | GPUI | cargo-deny `wrappers` |
| `fcard-core` | `fcard-io`, `fcard-logic`, `gpui-kit` | gọi `std::fs`, `std::process`, `std::thread::sleep` trực tiếp (phải qua `fcard-io` trên luồng nền) | clippy `disallowed-methods` |
| `fcard-extra-*` | `fcard-core` (và `fcard-logic`, `fcard-io` khi cần) | phụ thuộc extra khác; I/O trực tiếp | cargo-deny `wrappers`; clippy |
| `fcard-app` | tất cả | logic (chỉ ghép nối) | review |

Luật cargo-deny (mục 14) liệt kê cụ thể: `gpui-kit` chỉ được là phụ thuộc trực tiếp của `fcard-core` và các extra; mỗi `fcard-extra-*` chỉ được là phụ thuộc của `fcard-app`. Agent thêm phụ thuộc sai là `make check` đỏ.

### 4.2 Luồng chạy (thread) [N4, N5, P1, P2]

| Luồng | Làm gì | Giao tiếp |
|---|---|---|
| Main (GPUI) | UI, mọi entity, xử lý sự kiện | — |
| Executor nền của GPUI (pool) | đọc/ghi tệp, parse tree-sitter, chấm điểm fuzzy, đọc kết quả `rg` | `cx.background_spawn` → `Task`, kết quả quay về main kèm phiên bản |
| LSP: đọc, ghi, stderr (3 luồng mỗi server) | tách khung, parse JSON; ghi theo hàng đợi; dồn stderr vào log | kênh `async-channel` (đã có trong cây) |
| Terminal: `EventLoop` (1 luồng mỗi terminal) | đọc PTY, cập nhật `Term` | sự kiện qua kênh; main gộp redraw ≤ 60 Hz |
| Watcher (luồng của `notify`) | nhận inotify | kênh; gộp 100 ms trên executor nền |

Không có runtime async thứ hai (không tokio) [V3].

### 4.3 Thư mục dữ liệu trên đĩa

| Đường dẫn | Nội dung | Quyền |
|---|---|---|
| `$XDG_CONFIG_HOME/fcard/settings.json` | setting do người dùng viết; FCard không bao giờ ghi đè | người dùng |
| `$XDG_STATE_HOME/fcard/session.json` | phiên: project gần nhất, tab, focus, main class, zoom, kích thước khung | 0600 |
| `$XDG_STATE_HOME/fcard/backup/` | bản sao khẩn cấp của buffer chưa lưu [D3] | thư mục 0700, tệp 0600 |
| `$XDG_STATE_HOME/fcard/log/` | log xoay vòng, crash report [O1, O4] | 0700 |
| `$XDG_CACHE_HOME/fcard/jdtls/<hash16(root)>/` | dữ liệu workspace của jdtls | 0700 |

---

## 5. Lõi (`fcard-core`)

Lõi là "hệ điều hành nhỏ" của FCard. Nó không biết Java, terminal hay graph [K5].

### 5.1 Thành phần của lõi

| Thành phần | Trách nhiệm | Giấu bên trong | Tiêu chí |
|---|---|---|---|
| **Workspace** | Root project, mở/đóng project, cửa sổ chính, layout 5 slot, vòng đời extra, tắt app có trật tự | thứ tự khởi động, khôi phục phiên | P3, K1 |
| **Documents** | Mở, sửa, lưu, đóng tài liệu; phiên bản; dirty; tài liệu ảo chỉ đọc (mã thư viện); đổi tên; tải lại khi tệp đổi bên ngoài | ghi nguyên tử, so `mtime`, BOM/CRLF, bản sao khẩn cấp, bỏ qua sự kiện do chính mình ghi | D1–D7, F8 |
| **Editor host** | Khu giữa: tab, editor `gpui-component` cho mỗi tài liệu, tab đặc biệt (graph) | đặt provider LSP, diagnostics, folding cho vùng nhìn thấy, banner | P1, U7 |
| **Navigation** | `open(Location)`, Back/Forward, vị trí hiện tại | lịch sử 100 mục, chỉ ghi khi đổi tệp hoặc đổi symbol | U1 |
| **Commands + Keymap + Hub** | Đăng ký lệnh (action GPUI) kèm tên, phím, vị trí ở khu nút; ghi đè phím từ setting; vẽ khu nút 4 dòng; tooltip hiện phím | kiểm tra trùng phím khi khởi động | U1, U3 |
| **Settings** | Đọc `settings.json`, chia theo mục cho từng extra, kiểm tra, tải lại khi tệp đổi | giữ giá trị cũ khi lỗi, báo dòng lỗi | F3 |
| **State** | Lưu/đọc `session.json`, chia ngăn theo extra | ghi trễ 1 s, ghi khi thoát; tệp hỏng thì đổi tên `.bak` | F3 |
| **Outline** | Bản đồ cấu trúc (class, hàm, thuộc tính) của mỗi tài liệu và mỗi tệp được hỏi | parse trên luồng nền, trễ 150 ms sau lần sửa cuối, dùng parser do ngôn ngữ cung cấp | P9, C2 |
| **Problems** | Lỗi/cảnh báo theo đường dẫn (cả tệp chưa mở) | — | U7 |
| **Processes** | Spawn có giám sát, kill cả nhóm, dọn khi thoát | `process_group(0)`, `PR_SET_PDEATHSIG`, SIGTERM rồi SIGKILL sau 3 s | F6, S3 |
| **Notifications + Status bar + Log** | Thông báo có hành động; slot thanh trạng thái; log xoay vòng | panic hook | O1–O4, U5 |

### 5.2 Hợp đồng cho extra (điểm cắm) [K2, K3]

Extra chỉ thấy bốn thứ sau. Chữ ký dưới đây là bản phác; tên cụ thể chốt khi viết mã ở mốc M1, ý nghĩa thì không đổi.

**(1) Vòng đời**

```rust
pub trait Extra {
    fn id(&self) -> &'static str;                       // "terminal"
    fn activate(&self, host: &mut ExtraHost, cx: &mut App) -> anyhow::Result<()>;
}
```
Lõi gọi `activate` cho từng extra theo danh sách trong `fcard-app`, bỏ qua extra nằm trong `extras.disabled` của setting [K1]. Extra lỗi khi kích hoạt thì bị tắt, ghi log, báo người dùng; app vẫn chạy [N7].

**(2) Lệnh và khu nút**

```rust
host.command(Command {
    action: Box::new(RunStart),            // action GPUI
    title: "Run",
    default_key: Some("f5"),
    hub: Some(Hub::Run(0)),                // dòng Run, vị trí 0
    enabled: |cx| ...,                     // nút mờ khi false
});
```
Khu nút góc dưới phải được vẽ hoàn toàn từ danh sách này [U3]. Không extra nào tự vẽ nút lệnh ở chỗ khác.

**(3) Slot** (chỗ đặt view)

| Slot | Ai dùng | Ghi chú |
|---|---|---|
| `Left` | tree | một view |
| `Center` | lõi (tab tài liệu); graph đăng ký **loại tab** riêng | |
| `Right` | panel | một view |
| `Bottom` | terminal | một view |
| `Status` | java (trạng thái), focus (hàm đang xem), lõi (dòng:cột) | nhiều mục nhỏ |
| `Overlay` | search (bảng Ctrl+P) | hộp nổi |

Slot trống (extra bị tắt) thì khung đó thu lại, không để lỗ trống.

Bổ sung M1 (tree): `Workspace::global(cx)` cho extra mở tệp và đọc tài liệu (`open_path`, `document`, `active_document`); `Workspace::path_renamed(from, to)` để tài liệu đang mở đi theo khi tệp/thư mục bị đổi tên (xóa vào thùng rác không cần API: watcher đánh dấu `Deleted`); `ExtraHost::global_settings()` để đọc `files_exclude`.

**(4) Dịch vụ** (trait do lõi định nghĩa, extra cung cấp hoặc dùng)

```rust
/// Cấu trúc mã: hàm thuần, chạy trên luồng nền, không cần server.
pub trait StructureProvider: Send + Sync {
    fn handles(&self, path: &Path) -> bool;                        // *.java
    fn outline(&self, text: &Rope) -> Outline;                     // class, hàm, thuộc tính, vị trí
    fn type_view(&self, ty: &TypeRef, src: &dyn SourceReader) -> anyhow::Result<TypeView>;
    fn project_facts(&self, root: &Path, src: &dyn SourceReader) -> ProjectFacts; // Maven? source roots?
    fn run_targets(&self, facts: &ProjectFacts, outlines: &[Outline]) -> Vec<RunTarget>;
    fn test_target(&self, facts: &ProjectFacts, at: &SymbolPath) -> Option<TaskSpec>;
    fn new_file_template(&self, facts: &ProjectFacts, path: &Path) -> Option<String>;
}

/// Ngữ nghĩa: cần server, bất đồng bộ, có thể vắng mặt.
pub trait SemanticProvider {
    fn editor_providers(&self, doc: DocumentId, cx: &mut App) -> Lsp;  // gợi ý, hover, định nghĩa, quick fix
    fn workspace_symbols(&self, query: &str, cx: &mut App) -> Task<anyhow::Result<Vec<SymbolHit>>>;
    fn rename(&self, at: &Location, new_name: &str, cx: &mut App) -> Task<anyhow::Result<WorkspaceEdit>>;
    fn format(&self, doc: DocumentId, cx: &mut App) -> Task<anyhow::Result<Vec<TextEdit>>>;
    fn status(&self, cx: &App) -> LanguageStatus;                     // starting / importing 40% / ready / failed(lý do)
}

/// Chạy một lệnh có tương tác (terminal cung cấp, run dùng).
pub trait TaskHost {
    fn run(&self, spec: TaskSpec, window: &mut Window, cx: &mut App) -> anyhow::Result<TaskId>;
    fn stop(&self, id: TaskId, cx: &mut App);
    fn state(&self, id: TaskId, cx: &App) -> TaskState;              // running / exited(code)
}
```

Vì sao tách `StructureProvider` khỏi `SemanticProvider`: phần cấu trúc luôn chạy được, nhanh và thuần (test dễ); phần ngữ nghĩa có thể chết mà focus, panel, graph, Run vẫn đúng [N6, F1]. Đây cũng là chỗ cắm Go/Rust sau này [K4].

Vì sao có `TaskHost`: `run` cần terminal nhưng không được phụ thuộc crate `terminal` [K2]. Tắt terminal thì nút Run tự mờ, kèm tooltip "Requires the terminal extra" [K1].

**(5) Sự kiện** (Workspace phát qua `EventEmitter` của GPUI; extra `cx.subscribe`)

| Sự kiện | Khi nào | Ai nghe |
|---|---|---|
| `ProjectOpened { root, facts }` / `ProjectClosing` | mở/đóng project | mọi extra |
| `DocumentOpened(id)` / `DocumentClosed(id)` | mở/đóng tab | java (didOpen/didClose), focus |
| `DocumentEdited { id, version, changes }` | mỗi lần sửa, kèm danh sách thay đổi theo byte | java (didChange), focus (map vùng) |
| `DocumentSaved(id)` / `DocumentRenamed { id, from, to }` | | java |
| `FilesChanged(Arc<[FsChange]>)` | watcher, đã gộp | tree, search (chỉ mục tệp), java (didChangeWatchedFiles), graph |
| `LocationChanged(Location)` | đổi tệp hoặc đổi symbol đang đứng | panel, focus, status |
| `OutlineChanged(id)` | outline mới sẵn sàng | focus, panel, graph |
| `ProblemsChanged(paths)` | diagnostics mới | panel, tree, graph, focus (banner) |
| `SettingsChanged(section)` | setting đổi | extra sở hữu mục đó |

**(6) Setting và State theo ngăn:** mỗi extra khai báo một struct `serde` có giá trị mặc định cho ngăn của mình (`"terminal": {...}`), và một ngăn trong `session.json` (`"extras": {"run": {...}}`). Extra không đọc ngăn của extra khác.

### 5.3 Kiểu dữ liệu chung của lõi

| Kiểu | Định nghĩa | Ghi chú |
|---|---|---|
| `Location` | `{ path, target: File \| Line(u32) \| Symbol(SymbolPath) }` | đơn vị điều hướng, lưu được vào phiên |
| `SymbolPath` | ví dụ `["Account", "deposit(double)"]` | có kiểu tham số để phân biệt hàm overload |
| `Outline` | cây `Symbol { name, kind, detail, range, name_range, children }`, vị trí theo byte và dòng | kiểu của FCard, không phải của LSP |
| `SymbolKind` | `Package, Class, Interface, Enum, Record, Method, Constructor, Field, Constant, EnumMember, Other` | thêm `Struct, Trait, Function, Module` khi làm Go/Rust |
| `TypeView` | `{ name, decl: Location, fields: Vec<Member>, methods: Vec<Member>, uses: Vec<TypeRef> }`; `Member` mang `Location` riêng | Java: một tệp. Go sau này: gom hàm từ nhiều tệp theo receiver. Panel và graph chỉ đọc `TypeView` [K4] |
| `TextChange` | `{ range: Range<usize> (byte, trước khi sửa), text, old_end_point, new_end_point }` | chuyển từ `InputEdit` của editor |
| `Diagnostic` | `{ range (byte), severity, message, code, source }` | lõi tự đổi sang kiểu của editor |
| `TaskSpec` | `{ title, program, args: Vec<OsString>, cwd, env, reuse: bool }` | không có chuỗi shell [S3] |
| `ProjectFacts` | `{ root, kind: Maven \| Gradle \| Plain, source_roots, test_roots, class_index }` | `class_index`: tên class → đường dẫn, lấy từ danh sách tệp |

---

## 6. Các luồng quan trọng

### 6.1 Khởi động [P3, P9, R1]

| Bước | Luồng | Ngân sách |
|---|---|---|
| 1. `main`: log, panic hook, đọc `settings.json` (tệp nhỏ, trước khi có cửa sổ) | main | 20 ms |
| 2. GPUI khởi tạo, `gpui_kit::init`, theme, kích hoạt extra (chỉ đăng ký, không I/O) | main | 150 ms |
| 3. Mở cửa sổ, vẽ khung trống | main | ≤ 500 ms tính từ lúc chạy |
| 4. Nền: đọc `session.json`, kiểm tra bản sao khẩn cấp, liệt kê cấp đầu của cây, mở **chỉ tab đang hoạt động** | nền | ≤ 1 s tính từ lúc chạy: gõ được |
| 5. Nền: `rg --files` lập chỉ mục tệp, `ProjectFacts` → khởi động jdtls | nền | không chặn |
| 6. Các tab khác: tải khi được chọn | nền | |

Đo bằng mốc thời gian trong log (`FCARD_PERF=1`), kiểm ở mốc M0 và mỗi lần phát hành.

### 6.2 Sửa code và đồng bộ với jdtls [C1, C3, P1]

```
phím ─► Editor (gpui-component) sửa Rope
          ├─(đồng bộ) CompletionProvider::completions(rope, offset)  ─► Task: đợi một nhịp ─► gửi request
          └─(hàng đợi) InputEditsEvent ─► Documents: version+1, dirty ─► DocumentEdited
                                                 ├─► java: DocSync → didChange tăng dần (UTF-16) ─► hàng đợi ghi
                                                 ├─► focus: map vùng nhìn thấy, đặt lại fold nếu cần
                                                 └─► Outline: hẹn parse lại sau 150 ms
```

- **Thứ tự** [V8]: provider không gửi request ngay. Nó tạo `Task` chờ main thread xử lý xong hàng đợi sự kiện (lúc đó `didChange` đã vào hàng đợi ghi), rồi mới gửi. Hàng đợi ghi tới jdtls là FIFO, nên jdtls luôn nhận `didChange` trước request. Đây là **contract test CT2** (mục 13).
- **Lưới an toàn**: `DocSync` giữ một bản Rope "đã gửi" (áp đúng các thay đổi đã gửi). Lúc rảnh (2 s không gõ) và trước khi lưu, so với Rope của editor; lệch thì ghi log lỗi và gửi lại toàn văn (`didChange` full) [C3].
- **Đổi vị trí** [C1, V6, V7]: mọi chuyển đổi đi qua `fcard_logic::pos`:
  - `lsp_to_byte(line_text, utf16_col)`, `byte_to_lsp(...)`
  - `byte_to_editor(...)` cho API của editor (đếm theo ký tự)

  Clippy cấm `string_slice` để không ai cắt chuỗi bằng byte tùy tiện. Có proptest với chữ có dấu, emoji, CJK, CRLF.

### 6.3 Function focus (extra `focus`) [C2, U7, P6]

**Mục tiêu:** chỉ thấy một hàm, nhưng buffer vẫn là cả tệp.

1. **Chọn đích**: từ panel, graph, search, Ctrl+click, lệnh "Focus function at cursor" → `Location { target: Symbol(path) }`.
2. **Tìm vùng**: tra `Outline` (tree-sitter) → dòng đầu và dòng cuối của hàm. Dòng đầu kéo lên để gồm Javadoc và annotation liền trên (hàm thuần `logic::focus::member_span`).
3. **Áp lên editor**: lõi cung cấp `editor.set_visible_lines(doc, Some(a..=b))`, cài bằng folding [V5]:
   - candidate = `{(0, a)}` nếu `a ≥ 2`, và `{(b, số_dòng)}` nếu `b + 1 < số_dòng`; gập cả hai;
   - kết quả: dòng 0 (thường là `package ...;`) và vùng `a..=b` hiện, phần còn lại ẩn;
   - placeholder của fold hiện `⋯ 42 lines`.
4. **Giữ đúng khi sửa**: sau mỗi `DocumentEdited`, `focus` map vùng `a..=b` qua các thay đổi (`logic::focus::map_lines`). Lõi so fold hiện có của editor với fold mong muốn; khác thì đặt lại. Việc này xử lý cả ba trường hợp đã thấy trong mã [V5]: auto-import chèn ở đầu tệp, sửa ở dòng chữ ký hoặc dòng `}`, và highlighter thay candidate.
5. **Nhận diện lại**: khi `OutlineChanged`, chọn hàm đang chứa con trỏ; nếu con trỏ không ở trong hàm nào (Javadoc, hoặc đang focus cả class) thì chọn symbol trùng vùng đã map nhiều nhất (`logic::focus::reidentify`), miễn là nó không che mất con trỏ; không có thì giữ nguyên vùng. Đổi tên hàm vẫn giữ được focus, mã gõ dở không làm màn hình nhảy đi.
6. **Luật "con trỏ ra ngoài thì theo"**: nếu con trỏ rơi ra ngoài vùng (Ctrl+F nhảy tới chỗ khác, undo, đi tới định nghĩa trong cùng tệp), focus chuyển sang symbol chứa con trỏ; không có symbol thì chuyển sang xem cả tệp. Một luật thay cho nhiều trường hợp riêng.
7. **Banner** (trên editor, chỉ khi focus): `⚠ 2 errors outside this function` (bấm để nhảy) và `+1 import` (thay đổi ngoài vùng từ lần focus này).
8. **Thoát**: Esc hoặc lệnh Focus/File → bỏ fold, cuộn tới hàm.

**Đã biết là giới hạn:** dòng 0 luôn hiện (do thiết kế fold của editor). Trong lúc focus, mũi tên gập ở gutter bị tắt (candidate do FCard nắm).

### 6.4 Lưu [D1, D2, D6]

1. Lấy văn bản (Rope clone) trên main; mọi việc còn lại trên nền.
2. Thêm BOM nếu tệp gốc có. Nếu tệp gốc chủ yếu là CRLF thì đổi các `\n` đơn lẻ (dòng mới gõ) thành `\r\n`; dòng cũ không đụng tới (`logic::text::restore_line_endings`).
3. Ghi `.<tên>.fcard-tmp` cùng thư mục, `fsync`, giữ quyền tệp của bản gốc.
4. **So và đổi**: đọc `mtime` + kích thước của tệp đích; khác lần đọc trước thì dừng, trả `ChangedOnDisk` → hộp `Overwrite / Reload / Cancel`.
5. `rename` đè lên tệp đích, `fsync` thư mục. Symlink: ghi vào tệp thật mà link trỏ tới.
6. Ghi nhận `mtime` mới (để watcher bỏ qua sự kiện do chính mình gây ra); xóa bản sao khẩn cấp; phát `DocumentSaved`.

Lỗi (đĩa đầy, không có quyền) → buffer vẫn dirty, bản sao khẩn cấp còn, thông báo nói rõ cách xử lý [U5].

### 6.5 Không mất code chưa lưu [D3, F5]

- **Bản sao khẩn cấp**: buffer dirty được ghi vào `backup/` sau 2 s không gõ (nhiều nhất mất 2 s công sức khi crash).
- Mở lại app: còn bản sao → hỏi `Restore / Discard` cho từng tệp, có xem khác biệt.
- Đóng tab, đóng app khi còn dirty → `Save / Discard / Cancel`. Autosave khi rời tab hoặc cửa sổ mất focus (setting `editor.autosave`, mặc định bật).
- Panic: hook ghi crash report. Không cố truy cập state GPUI trong panic; dữ liệu đã nằm trong bản sao khẩn cấp.

### 6.6 Tệp đổi bên ngoài [F7, F8, D2]

- Watcher (`notify`, đệ quy, bỏ `target/`, `build/`, `node_modules/`, `.git/objects/`) → gộp 100 ms → `FilesChanged`.
- Tài liệu sạch → tự tải lại, giữ con trỏ và focus. Tài liệu dirty → banner `Changed on disk: Reload / Keep mine`.
- Tệp bị xóa khi đang mở → tab ghi `Deleted`, lưu sẽ tạo lại.
- Tràn hàng đợi inotify → quét lại các tệp đang mở, làm mới cây, báo jdtls.

### 6.7 Sửa trên nhiều tệp: rename, quick fix [D5]

Mọi `WorkspaceEdit` đi vào **buffer**, không ghi thẳng xuống đĩa. Tệp chưa mở được mở ngầm (không thành tab). Xong thì hiện `Renamed in 7 files (unsaved): Save all / Undo all`. Lưu dùng lại đường lưu an toàn ở mục 6.4; hoàn tác dùng undo của từng tài liệu. Không cần giao dịch nhiều tệp trên đĩa.

### 6.8 Tắt app [F6]

`ProjectClosing` → extra dọn dẹp → lưu phiên → hỏi buffer dirty → jdtls nhận `shutdown`/`exit` (chờ 2 s rồi kill) → terminal: SIGHUP rồi SIGKILL cả nhóm sau 3 s.

Nếu FCard bị kill:
- jdtls và `rg` có `PR_SET_PDEATHSIG` nên tự chết theo.
- Shell và JVM trong terminal nhận SIGHUP từ kernel khi đầu master của PTY đóng.

Kiểm bằng `pgrep` trong checklist.

---

## 7. Các extra

Mỗi extra: mục đích, cung cấp gì, dùng gì của lõi, điểm khó.

### 7.1 `tree`: cây thư mục (slot `Left`)
- Mở lười (đọc thư mục trên nền), thư mục trước rồi tệp, theo bảng chữ cái; bỏ các mục trong `files.exclude`.
- Đánh dấu: tệp đang mở, dirty, có lỗi (từ Problems).
- Menu chuột phải: New File, New Folder, Rename, Move to Trash, Copy Path. Tệp `.java` mới lấy nội dung từ `StructureProvider::new_file_template` (có dòng `package` đúng theo source root) [D4].
- Dùng: Documents (đổi tên tệp đang mở), `FilesChanged`.

### 7.2 `java`: ngôn ngữ Java (dịch vụ `StructureProvider` + `SemanticProvider`)
**Cấu trúc (tree-sitter, trong process):**
- `outline`: query tree-sitter-java lấy class/interface/enum/record, hàm, constructor, field, cùng kiểu khai báo dưới dạng chữ (đủ cho panel "name: type").
- `project_facts`: có `pom.xml` → Maven (source root `src/main/java`, test `src/test/java`); có `build.gradle*` → Gradle (chỉ sửa, không Run); còn lại → Plain (source root suy từ dòng `package`).
- `run_targets`: lớp có `public static void main(String[])`.
- `test_target`: hàm có `@Test`.

**Ngữ nghĩa (jdtls qua LSP client chung trong `fcard-io`):**
- *Tìm jdtls*, theo thứ tự: setting `java.jdtls.path` → biến `FCARD_JDTLS` → `~/.vscode/extensions/redhat.java-*/server` (bản mới nhất) → `/usr/share/java/jdtls` → `jdtls` trong PATH. Không có thì trạng thái `Java: not found` kèm cách sửa; editor vẫn dùng được [I3].
- *Tìm Java runtime* (≥ 21), theo thứ tự: `java.home` → `JAVA_HOME` → JRE kèm extension → `java` trong PATH.
- *Lệnh chạy*: `java -Declipse.application=org.eclipse.jdt.ls.core.id1 -Dosgi.bundles.defaultStartLevel=4 -Declipse.product=org.eclipse.jdt.ls.core.product -Xms100m -Xmx1G -XX:+UseParallelGC -XX:GCTimeRatio=4 -XX:AdaptiveSizePolicyWeight=90 -jar <launcher> -configuration <config_linux sao chép vào cache> -data <cache>/jdtls/<hash>` [R4, V13]. Danh sách cờ JVM ghi đè được bằng `java.jdtls.vmargs`.
- *Khai báo khả năng*: sync tăng dần, completion (không snippet; có `resolveSupport` cho `additionalTextEdits`), hover, definition, documentSymbol, workspaceSymbol, codeAction (literal + `workspace/executeCommand`), rename (có prepare), formatting, publishDiagnostics, `workspace/applyEdit`, `didChangeWatchedFiles`, `workDoneProgress`.
- *Trạng thái*: nhận `language/status` và `$/progress` của jdtls → slot `Status` (`Java: importing 40%`) [O3].
- *Mã thư viện*: định nghĩa trỏ tới URI `jdt://` → gọi `java/classFileContents` → mở **tài liệu ảo chỉ đọc**.
- *Sống/chết* [F1, F2]: request có timeout (completion 5 s, còn lại 10 s); server chết → khởi động lại với backoff, tối đa 3 lần trong 5 phút, mở lại mọi tài liệu với nội dung hiện tại; quá giới hạn → `Java: failed` kèm nút Restart.

### 7.3 `focus`: function focus
Mục 6.3. Đăng ký: lệnh `Toggle Focus/File` (Alt+F, dòng Nav), `Exit Focus` (Esc trong editor), slot `Status` (tên hàm đang xem).

### 7.4 `panel`: thông tin class (slot `Right`)
- Class hiện tại = type trong cùng chứa con trỏ (hoặc node đang chọn ở graph) → `StructureProvider::type_view`.
- Hiện:
  - **Attributes**: `name : type`.
  - **Functions**: `name(params) : return`. Highlight hàm đang focus; chấm đỏ cho hàm có lỗi (Problems giao với vùng hàm); đánh dấu "đang dùng" cho các hàm được gọi trong hàm đang focus (định danh trong thân hàm trùng tên hàm, giống hàm `uses`, §13.1).
  - **Links**: `TypeView.uses` giao với `class_index` của project, chỉ chiều ra.
- Bấm hàm → focus. Bấm link → mở class đó.

### 7.5 `graph`: duyệt bằng graph (loại tab ở slot `Center`)
- Node gốc = source root. Con của package = package con (gộp chuỗi folder một con, `logic::folders::collapse`) + class (tệp `.java`). Con của class = hàm và thuộc tính (từ `type_view`, đọc tệp trên nền kể cả khi chưa mở).
- Bố cục **thuần và cố định** (`logic::graph::layout`): node hiện tại ở giữa, con xếp quanh theo thứ tự chữ cái trên vòng tròn (quá 24 con thì thêm vòng). Cùng dữ liệu → cùng vị trí [U6].
- Vẽ: node là `div` đặt vị trí tuyệt đối, cạnh vẽ bằng `canvas`. Breadcrumb ở trên. Chấm đỏ theo Problems.
- Bấm hàm → `open(Location)` với focus. Chọn class → panel cập nhật.

### 7.6 `terminal`: terminal (slot `Bottom`, dịch vụ `TaskHost`) [P8, F6]
- `alacritty_terminal`: `tty::new` (shell = `$SHELL` hoặc `program + args` của `TaskSpec`, `TERM=xterm-256color`, `COLORTERM=truecolor`), `Term`, `EventLoop`.
- Vẽ: khóa `Term` thật ngắn để chụp các dòng đang thấy; gom ô cùng kiểu thành text run; cache dòng đã shape theo nội dung; redraw ≤ 60 Hz dù output dồn dập.
- Phím → chuỗi escape (xterm, có cursor mode của app); paste có bracketed paste; Ctrl+Shift+C/V; chọn bằng chuột; cuộn.
- Scrollback mặc định **5.000 dòng** (setting). Mỗi ô của Alacritty tốn khoảng 24 byte, nên 10.000 dòng × 200 cột ≈ 48 MB mỗi terminal: số mặc định được chọn để giữ R1.
- Ctrl+click: `logic::stacktrace::find_at(line, col)` nhận `at com.acme.Account.deposit(Account.java:42)` → tra `class_index` theo tên đầy đủ → `open(Location::Line)` → focus tự chọn hàm chứa dòng đó [C6].
- Chép phần vẽ và xử lý phím có tham khảo `gpui-terminal` (MIT/Apache): ghi nguồn trong `NOTICE` [L2].
- Chưa làm: mouse reporting cho app trong terminal (Should, sau).

### 7.7 `run`: chạy project (dòng Run của khu nút)
- `run_targets` từ `StructureProvider`; nhiều main thì dropdown; lựa chọn lưu trong State theo project.
- Lệnh (`logic::run_cmd`, có test):

  | Loại project | Run | Test một hàm |
  |---|---|---|
  | Maven | `mvn -q compile exec:java -Dexec.mainClass=<fqcn>` | `mvn -q test -Dtest=<Class>#<method> -Dsurefire.failIfNoSpecifiedTests=false` |
  | Plain | `java <đường/dẫn/Main.java>` (Java 22+ tự biên dịch các tệp liên quan) | không hỗ trợ (nút mờ) |
  | Gradle | báo `Gradle is not supported; use the terminal` | như Run |

- `TaskHost::run` với `title: "Run"` và `reuse: true`. Stop → `TaskHost::stop` (SIGTERM cả nhóm, 3 s sau SIGKILL).
- Lần đầu chạy `exec:java`, Maven có thể tải plugin từ mạng: đây là hành động người dùng bấm, đúng S2.

### 7.8 `search`: Ctrl+P (slot `Overlay`)
- Một ô, tiền tố quyết định loại (`logic::palette::parse`):

  | Gõ | Tìm | Nguồn |
  |---|---|---|
  | `Account` | tên tệp | chỉ mục `rg --files` (tôn trọng `.gitignore`), cập nhật theo `FilesChanged`; chấm điểm chuỗi con có thứ tự (`logic::fuzzy`) |
  | `@deposit` | symbol | `SemanticProvider::workspace_symbols`; jdtls chưa sẵn sàng thì tìm trong outline của các tài liệu đang mở |
  | `/balance` | chữ trong project | `rg --json -S -F --max-columns 300`, tối đa 500 kết quả, hủy process cũ khi gõ tiếp (trễ 150 ms) |
  | `>save` | lệnh | danh sách Commands của lõi |
- Kết quả là hàm thì mở thẳng function focus. Ctrl+F trong tệp là tính năng có sẵn của editor.

---

## 8. Hiệu năng và tài nguyên

### 8.1 Ngân sách

| Hạng mục | Ngân sách | Cách giữ |
|---|---|---|
| Phím → chữ trên màn hình [P1] | p99 < 16 ms | Việc của FCard trên đường phím chỉ tỉ lệ với cỡ thay đổi: tăng version, đưa `didChange` vào hàng đợi, map vùng focus, hẹn timer. Không có thao tác toàn văn trên main |
| Khởi động [P3] | cửa sổ ≤ 500 ms, gõ được ≤ 1 s | mục 6.1; chỉ tải tab đang hoạt động |
| Chuyển focus [P6] | < 100 ms | outline đã có sẵn; chỉ đặt 2 fold |
| RAM [R1] | ≤ 300 MB | đo ở M0 phần nền (GPUI + wgpu + driver Vulkan, ước 80–150 MB, **chưa đo**); scrollback 5.000 dòng; tab chưa chọn chưa tải; outline giữ dạng gọn, không giữ cây tree-sitter của tệp chưa mở |
| CPU lúc rảnh [R2] | ~0 % | không vòng lặp chờ; timer chỉ đặt khi có việc; con trỏ nhấp nháy dùng cơ chế của editor |
| Ctrl+P tệp [P7] | < 100 ms mỗi phím, 10.000 tệp | chấm điểm trên nền, lấy 50 kết quả đầu; cần thì đổi sang `nucleo-matcher` |

### 8.2 Kỹ thuật chung
- Danh sách dài (cây, kết quả tìm, dòng terminal) dùng list ảo của `gpui-kit`: chỉ vẽ phần nhìn thấy.
- Mọi kết quả từ nền mang phiên bản tài liệu; cũ hơn thì bỏ [N4].
- Đo được: `FCARD_PERF=1` ghi thời gian khung hình, thời gian mở tệp, thời gian khởi động vào log.

---

## 9. Lỗi và phục hồi [F1–F8, U5]

**Mô hình lỗi:**
- `fcard-logic` và `fcard-io` dùng enum lỗi có kiểu, để nơi gọi rẽ nhánh được (ví dụ `SaveError::ChangedOnDisk`).
- Ranh giới lõi/extra dùng `anyhow` (đồng bộ với `Task` của GPUI).
- Không có `unwrap`, `expect`, `panic!`, index trực tiếp ngoài test (clippy chặn) [F4].
- Lỗi tới người dùng qua `Notifications`, câu chữ theo dạng "chuyện gì + bạn làm gì tiếp".

| Sự cố | Hành vi |
|---|---|
| Không tìm thấy jdtls hoặc Java ≥ 21 | `Java: not found` + hướng dẫn; editor, focus, panel, graph, terminal vẫn chạy |
| jdtls chết, treo | khởi động lại có backoff; request quá hạn bị bỏ êm (completion) hoặc báo (rename) |
| `settings.json` sai | giữ setting cũ, báo dòng/cột lỗi; khóa lạ thì cảnh báo |
| `session.json` hỏng | đổi tên `.bak`, bắt đầu phiên trống, báo |
| Đĩa đầy, không có quyền khi lưu | buffer giữ dirty, bản sao khẩn cấp còn, báo |
| Tệp không đọc được, nhị phân, > 5 MB | không mở để sửa, báo lý do [D7] |
| Symlink vòng | watcher và cây không đi theo symlink thư mục |
| Thiếu `rg` | tìm tệp và tìm chữ tắt, báo `Install ripgrep` |
| Spawn PTY lỗi | báo; Run mờ |
| Không có GPU/Vulkan | in lỗi ra stderr và log, thoát mã 1 (chỉ `main.rs` được thoát) |
| Panic | crash report; lần mở sau đề nghị khôi phục từ bản sao khẩn cấp |

---

## 10. Bảo mật và riêng tư [S1–S5]

- **Không có mã mạng** trong cây phụ thuộc [V3]; cargo-deny cấm thêm `reqwest`, `tokio`, `openssl`, `native-tls`. FCard không telemetry, không tự cập nhật.
- **Không hỏi tin cậy folder** (người dùng chốt 2026-12-03): jdtls chạy ngay khi mở project, kể cả folder lạ. Rủi ro đã chấp nhận: jdtls import Maven có thể tải thư viện và chạy plugin build. Lệnh của project (Run, Test) vẫn chỉ chạy khi người dùng bấm [S2].
- **Process**: chỉ `fcard-io` được spawn, luôn bằng danh sách tham số, không qua shell (clippy cấm `Command::new` ở crate khác). Terminal chạy `$SHELL` là chủ ý của người dùng.
- **Log**: chỉ đường dẫn và sự kiện; nội dung tin nhắn LSP chỉ ghi khi bật `java.trace`.
- **Tệp trạng thái** (phiên, bản sao khẩn cấp, log) quyền 0600/0700 vì chứa code.
- **Phụ thuộc**: `cargo deny check advisories` trong mỗi lần kiểm tra; `Cargo.lock` được commit; chỉ nguồn crates.io.

---

## 11. Quan sát được [O1–O4]

- Log: crate `log` + bộ ghi tệp nhỏ tự viết (xoay vòng 5 MB × 3). Mức độ qua `FCARD_LOG=debug`.
- `java.trace: true` → `log/lsp-java.log` ghi toàn bộ tin nhắn.
- Thanh trạng thái: trạng thái jdtls (kèm lý do lỗi), hàm đang focus, dòng:cột, CRLF/LF.
- Crash report: backtrace, phiên bản, 200 dòng log cuối, ở `log/crash-<thời gian>.txt`; lần mở sau báo đường dẫn.

---

## 12. Trải nghiệm, truy cập, nền tảng [U1–U7, A1–A4, E1–E5]

- **Bàn phím trước:** mọi lệnh có phím; khu nút hiện phím khi rê chuột; `>` trong Ctrl+P liệt kê lệnh [U1].
- **Phím mặc định** (đổi được trong `keymap`):

  | Lệnh | Phím |
  |---|---|
  | Open Folder | Ctrl+O |
  | Save | Ctrl+S |
  | Close Tab | Ctrl+W |
  | Back / Forward | Alt+← / Alt+→ |
  | Search Files / Symbols / Text | Ctrl+P / Ctrl+T / Ctrl+Shift+F |
  | Toggle Focus/File | Alt+F |
  | Open Graph | Ctrl+Shift+G |
  | Run / Stop / Run Test | F5 / Shift+F5 / Ctrl+F5 |
  | New Terminal / Focus Terminal | Ctrl+Shift+\` / Ctrl+\` |
  | Go to Definition | F12 |
  | Rename | F2 |
  | Format | Ctrl+Shift+I |
  | Quick Fix | Ctrl+. |
  | Settings | Ctrl+, |
  | Zoom | Ctrl+= / Ctrl+- / Ctrl+0 |
- **Giao diện tiếng Anh, không chú thích**; trạng thái bằng highlight trong danh sách [U2].
- **Cỡ chữ** đổi được; zoom lưu trong phiên, không ghi vào `settings.json` [A1].
- **Theme**: sáng và tối của `gpui-kit`, kiểm độ tương phản ≥ 4.5:1 [A2]; lỗi có cả biểu tượng, không chỉ màu [A3].
- **Trình đọc màn hình**: GPUI trên Linux chưa hỗ trợ; ghi là giới hạn [A4].
- **Nền tảng**: Wayland trước [E1]; HiDPI và tỷ lệ không nguyên do GPUI lo, kiểm trên máy thật [E2]; X11 bật sẵn trong `gpui-kit`, kiểm sau [E3]; IME để sau [E5].

---

## 13. Kiểm thử [T1–T5]

| Tầng | Cái gì | Công cụ |
|---|---|---|
| Thuần (`fcard-logic`) | `pos`, `focus` (map, span, reidentify), `run_cmd`, `stacktrace`, `fuzzy`, `palette`, `folders`, `graph::layout`, `text` (BOM/CRLF), `lsp::framing`, outline Java (dữ liệu mẫu), port 4 hàm của prototype JS (§13.1) kèm test | `cargo test`, `proptest`; `cargo fuzz` cho `framing`, `stacktrace`, `rg` JSON |
| I/O (`fcard-io`) | ghi nguyên tử, `ChangedOnDisk`, thùng rác (đặt `XDG_DATA_HOME` tạm), watcher gộp, kill cả nhóm (`sh -c 'sleep 100 & sleep 100'`), LSP client với **server giả** (phát lại kịch bản ghi từ jdtls thật) | `cargo test` |
| Lõi + extra | luồng tài liệu (mở → sửa → sự kiện → lưu), focus trên editor thật, panel/graph từ outline | nền test không màn hình của GPUI (`TestAppContext`, `VisualTestContext`, feature `test-support`) |
| **Contract test** với `gpui-kit` | CT1: ngữ nghĩa fold [V5]; CT2: thứ tự completion vs sự kiện sửa [V8]; CT3: `Position` theo ký tự [V6]; CT4: CRLF/BOM [V9]; CT5: `ShowDocumentHandler` chặn được điều hướng | như trên; **chạy lại mỗi khi nâng `gpui-kit`** |
| Tay | checklist theo mốc trong `docs/checklist.md`: Wayland, HiDPI, `htop`/`vim`/`lazygit` trong terminal, `pgrep` sau khi thoát, RAM, thời gian khởi động | người |
| Độ phủ | `cargo llvm-cov` trên `fcard-logic`, ngưỡng chỉ tăng | CI |

Ngoài ra: kiểm khởi động khi tắt từng extra [K1].

### 13.1 Behaviour inherited from the JS prototype
Prototype JS đã gỡ (2026-12-03); 4 hàm thuần sau cần port sang `fcard-logic`, mỗi test case bên dưới thành một test Rust. Symbol có `kind`, `name`, `detail`, `children`; kind số theo `SymbolKind` của VS Code (LSP lớn hơn 1 đơn vị).
- `findClasses(symbols, prefix)`: lấy kind kiểu (class 4, enum 9, interface 10, struct 22), đệ quy vào `children`, `path` nối bằng `.`. Test: cây `Account`{field `balance`, `id`; method `add(long)`, `add(int)`; class `Inner`} → paths `['Account', 'Account.Inner']`.
- `fields(cls)`: con có kind property 6, field 7, constant 13, enum member 21 → `{name, type}`; `type` = `detail` bỏ `^\s*:\s*` đầu và trim. Test: `balance` với detail `" : long"` → `{name:'balance', type:'long'}`.
- `methods(cls)`: con có kind method 5, constructor 8 → `{key: name, type, symbol}`; `key` giữ cả kiểu tham số nên overload không trùng. Test: → keys `['add(long)', 'add(int)']` (giữ thứ tự).
- `uses(code, name)`: khớp nguyên định danh (không dính `[\w$]` hai bên, `$` được escape); chỉ so tên nên biến cục bộ che trường vẫn tính. Test: `uses('this.balance += x;','balance')` = true; `uses('balanceX = paid;','balance')` = false; `uses('paid = 1;','id')` = false.
- Test `view.graph('A<T>', [], methods)` (không port, giao diện sẽ viết lại): HTML phải escape `<`,`>` thành `&#60;`,`&#62;` và chứa `data-key="add(int)"`.

---

## 14. Hàng rào cho agent [G1–G13]

Áp dụng bốn lớp của skill `go-agent-guardrails`, đổi sang Rust. Khi dựng thật, dùng skill `rust-agent-guardrails` làm khung.

### 14.1 Lint (`Cargo.toml` của workspace)

```toml
[workspace.lints.rust]
unsafe_code = "deny"            # ngoại lệ duy nhất: pre_exec trong fcard-io, có #[expect(..., reason)]
unused_must_use = "deny"

[workspace.lints.clippy]
all = { level = "deny", priority = -1 }
pedantic = { level = "warn", priority = -1 }     # cổng chạy với -D warnings
module_name_repetitions = "allow"
must_use_candidate = "allow"
missing_errors_doc = "allow"
unwrap_used = "deny"
expect_used = "deny"
panic = "deny"
indexing_slicing = "deny"
string_slice = "deny"            # cắt chuỗi theo byte dễ panic giữa ký tự
todo = "deny"
unimplemented = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"
exit = "deny"
allow_attributes = "deny"        # dùng #[expect(lint, reason = "...")]
allow_attributes_without_reason = "deny"
undocumented_unsafe_blocks = "deny"
await_holding_lock = "deny"
await_holding_refcell_ref = "deny"
cognitive_complexity = "deny"
```

### 14.2 `clippy.toml` theo tầng

Clippy dùng tệp gần crate nhất, không gộp, nên mỗi tầng một tệp, lặp lại ngưỡng chung:

| Tệp | Ngưỡng chung | `disallowed-methods` riêng |
|---|---|---|
| `crates/fcard-logic/clippy.toml` | `too-many-lines-threshold = 80`, `cognitive-complexity-threshold = 20`, `too-many-arguments-threshold = 5`, `excessive-nesting-threshold = 4`, `allow-unwrap-in-tests`, `allow-expect-in-tests`, `allow-indexing-slicing-in-tests`, `allow-panic-in-tests` | `std::fs::*`, `std::process::Command::new`, `std::env::var*`, `std::thread::spawn`, `std::net::*` |
| `crates/fcard-io/clippy.toml` | như trên | `std::thread::sleep` |
| `crates/fcard-core/clippy.toml` và `crates/extras/clippy.toml` | như trên | `std::fs::*`, `std::process::Command::new`, `std::thread::sleep`, `std::thread::spawn` (I/O phải qua `fcard-io` trên executor nền) |

### 14.3 `deny.toml`

```toml
[licenses]
allow = ["MIT", "Apache-2.0", "Apache-2.0 WITH LLVM-exception", "BSD-2-Clause", "BSD-3-Clause",
         "ISC", "Zlib", "Unicode-3.0", "BSL-1.0", "CC0-1.0"]
exceptions = [{ crate = "option-ext", allow = ["MPL-2.0"] }]   # qua dirs → gpui-kit-assets, dùng nguyên bản

[advisories]
yanked = "deny"

[sources]
unknown-registry = "deny"
unknown-git = "deny"

[bans]
wildcards = "deny"
multiple-versions = "warn"
deny = [
  { crate = "gpui-kit", wrappers = ["fcard-core", "fcard-extra-tree", "fcard-extra-java", "fcard-extra-focus",
                                    "fcard-extra-panel", "fcard-extra-graph", "fcard-extra-terminal",
                                    "fcard-extra-run", "fcard-extra-search"] },
  { crate = "fcard-extra-tree", wrappers = ["fcard-app"] },
  # ... một dòng cho mỗi extra
  { crate = "tokio" }, { crate = "reqwest" }, { crate = "openssl" }, { crate = "native-tls" },
]
```

Luật `wrappers` áp được cho thành viên workspace (canary M0 xác nhận). `disallowed-methods` không nhận glob `std::fs::*`: liệt kê từng hàm. `crates/extras/clippy.toml` có hiệu lực cho mọi extra (clippy tìm lên thư mục cha).

### 14.4 Cổng kiểm tra (`Makefile` ở gốc repo)

| Đích | Gồm | Ai chạy |
|---|---|---|
| `make check` | `cargo fmt --check` → `cargo clippy --workspace --all-targets -- -D warnings` → `cargo test --workspace` → `cargo deny check` | agent, hook commit, hook `Stop` |
| `make ci` | `check` + `cargo llvm-cov` (ngưỡng `fcard-logic`) + `cargo +nightly fuzz` 10 s mỗi đích + `cargo build --release` | GitHub Actions |
| `make fmt` | `cargo fmt` | người, agent |
| `make setup` | `git config core.hooksPath .githooks`, cài `cargo-deny`, `cargo-llvm-cov`, `cargo-fuzz` | một lần sau khi clone |

### 14.5 Hook, CI, luật cho agent
- `.githooks/pre-commit`: `exec make check`.
- `.claude/settings.json`: hook `Stop` chạy `make check` (đỏ → chặn báo xong; có chốt `stop_hook_active` chống lặp). `permissions.deny` cấm sửa `Cargo.toml` (mục lints), mọi `clippy.toml`, `deny.toml`, `rust-toolchain.toml`, `Makefile`, `.githooks/`, `.claude/`, `.github/`, `AGENTS.md`; cấm `git commit --no-verify`.
- `.github/workflows/check.yml`: `ubuntu-latest`, cài thư viện hệ thống cho GPUI (danh sách lấy từ tài liệu của Zed lúc dựng), toolchain theo `rust-toolchain.toml` (1.99.0), cache, `make ci`. Bật branch protection cho `main`.
- `AGENTS.md` (và `CLAUDE.md` chứa `@AGENTS.md`):
  - kiến trúc mục 4;
  - extra không gọi nhau, cần gì thì qua hợp đồng của lõi;
  - không I/O trên main thread;
  - mọi đổi vị trí qua `fcard_logic::pos`;
  - không `unwrap`, ngoại lệ dùng `#[expect(..., reason)]`;
  - hàm parse dữ liệu vào phải có fuzz hoặc proptest;
  - không thêm crate khi chưa hỏi;
  - chạy `make check` trước khi báo xong.
- **Canary** [G13]: tệp cố tình sai trong `fcard-logic` (import GPUI, `unwrap`, `v[0]`, `&s[1..]`, `#[allow]` không lý do, `std::fs::read`) và một extra phụ thuộc extra khác: `make check` phải đỏ đủ các mục, và hook phải chặn commit.

---

## 15. Cấu trúc repo

```
FCard/                         (git repo, GitHub)
  demo/
  docs/        criteria.md  editor-architecture.md  checklist.md  main_layout.png
  AGENTS.md  CLAUDE.md  Makefile  NOTICE
  .githooks/pre-commit   .claude/   .github/workflows/check.yml
  app/
    Cargo.toml (workspace)  Cargo.lock  rust-toolchain.toml  deny.toml
    crates/
      fcard-logic/   src/{pos, text, focus, run_cmd, stacktrace, fuzzy, palette, folders, graph, outline/java, lsp/framing}.rs  clippy.toml
      fcard-io/      src/{fs, watch, process, lsp, pty, rg}.rs  clippy.toml
      fcard-core/    src/{workspace, documents, editor, nav, commands, hub, settings, state, outline, problems, notify, log, contracts}.rs  clippy.toml
      extras/        clippy.toml
        tree/  java/  focus/  panel/  graph/  terminal/  run/  search/
      fcard-app/     src/main.rs
    fuzz/            (cargo-fuzz: framing, stacktrace, rg_json)
```

---

## 16. Cách thêm tính năng mới [K3, X2]

1. **Qua cửa X2:** tính năng có phục vụ "code có gợi ý" hoặc "chạy project" không? Không thì dừng.
2. Tạo `crates/extras/<tên>/`, chỉ phụ thuộc `fcard-core` (và `fcard-logic`, `fcard-io` nếu cần).
3. Cài `Extra::activate`: đăng ký lệnh (kèm vị trí khu nút), view vào slot, nghe sự kiện, khai báo ngăn setting và ngăn State.
4. Cần năng lực của extra khác? **Không phụ thuộc trực tiếp** (cargo-deny chặn). Dùng dịch vụ có sẵn của lõi, hoặc đề xuất thêm một hợp đồng vào lõi. Thêm hợp đồng là thay đổi thiết kế: ghi vào tài liệu này trước.
5. Logic thuần đặt ở `fcard-logic` kèm test; thêm dòng vào `docs/checklist.md` nếu có UI.
6. Thêm extra vào danh sách trong `fcard-app` và thêm một dòng `wrappers` trong `deny.toml`.
7. Thêm dòng vào bảng truy vết (mục 17).

**Thêm một ngôn ngữ (ví dụ Go)** [K4]: tạo `fcard-extra-go`, gồm:
- `StructureProvider` bằng `tree-sitter-go` (phải cùng phiên bản `tree-sitter` 0.26 với `gpui-kit`): `type_view` gom hàm theo receiver từ nhiều tệp trong package, mỗi `Member` mang `Location` riêng;
- `SemanticProvider` bằng `gopls` qua LSP client chung;
- `run_targets` là `go run .`.

**Hiện có:** Go và Rust có phần cấu trúc, gợi ý mã kèm tự thêm import, báo lỗi, hover, đi tới định nghĩa (`gopls`, `rust-analyzer`). Chung một crate `fcard-extra-lang` (grammar nằm ở `fcard-logic::outline::code`) nhưng là hai extra `go`, `rust`, tắt riêng bằng `"extras.disabled"` (cần mở lại app); máy chủ không chạy được thì app **hỏi** (Install / Not now), đồng ý mới chạy `rustup component add` / `go install` trong terminal rồi khởi động lại; nút hub **Extensions** mở một tab ở giữa liệt kê ngôn ngữ (`Extra::package`) để bật tắt và cài máy chủ; chưa có quick fix, rename, format và Run. Method trong `impl`/có receiver được gom trong một tệp.

Focus, panel, graph, search, run không đổi. Phần đã biết phải lo thêm: hàm sinh bởi macro/`derive` (Rust) không có mã nguồn để focus, `#[cfg]` có thể ẩn hoặc trùng hàm (theo `DESIGN.md`).

---

## 17. Truy vết tiêu chí → thiết kế → kiểm chứng

| Tiêu chí | Thiết kế | Kiểm chứng |
|---|---|---|
| D1 lưu nguyên tử | 6.4 | test `fcard-io` |
| D2 không ghi đè thay đổi ngoài | 6.4 bước 4, 6.6 | test + checklist |
| D3 không mất code chưa lưu | 6.5 | test panic có chủ ý + checklist |
| D4 xóa khôi phục được | 7.1 (thùng rác) | test |
| D5 sửa nhiều tệp | 6.7 | test lõi |
| D6 giữ BOM/CRLF | 6.4 bước 2, V9 | test `text` + CT4 |
| D7 tệp nhị phân/lớn | 9 | test |
| P1 phím < 16 ms | 6.2, 8 | đo `FCARD_PERF` |
| P2 không I/O trên main | 4.2, 14.2 | clippy `disallowed-methods` |
| P3 khởi động ≤ 1 s | 6.1 | đo |
| P6 chuyển focus < 100 ms | 6.3, 8 | đo |
| P8 terminal không treo UI | 7.6 | checklist (`seq 100000`) |
| P9 dùng được khi jdtls chưa sẵn | N6, 6.1 | checklist |
| R1 ≤ 300 MB | 8.1 | đo ở M0 và mỗi lần phát hành |
| R2 CPU rảnh ~0 | 8.1 | đo |
| R4 giới hạn heap jdtls | 7.2 | cấu hình |
| F1 jdtls chết | 7.2 | test server giả + checklist `kill -9` |
| F2 timeout | 7.2 | test server giả |
| F3 setting/phiên hỏng | 5.1, 9 | test |
| F4 không panic | 9, 14.1 | clippy |
| F5 panic có báo cáo | 6.5, 11 | test |
| F6 không process mồ côi | 6.8, 7.6 | test + `pgrep` |
| F7 sự kiện tệp dồn dập | 6.6 | test watcher + checklist `git checkout` |
| F8 lỗi hệ tệp | 6.6, 9 | test |
| C1 UTF-16 ↔ byte ↔ ký tự | 6.2, V6, V7 | proptest + CT3 |
| C2 focus luôn đúng hàm | 6.3 | test `focus` + CT1 |
| C3 buffer khớp jdtls | 6.2 | CT2 + so định kỳ |
| C4 áp edit đúng | 6.7 | test với dữ liệu ghi từ jdtls |
| C5 tách khung LSP | 13 | fuzz |
| S1 không mạng | 10, V3 | cargo-deny + `ss -p` |
| S2 không tự chạy lệnh của project | 10, 7.7 | checklist |
| S3 không chuỗi shell | 10, 14.2 | clippy |
| S5 lỗ hổng phụ thuộc | 14.3 | cargo-deny |
| M1 phụ thuộc một chiều | 4.1 | cargo-deny `wrappers` |
| M5 độ dài, độ phức tạp | 14.1–14.2 | clippy |
| T1–T4 | 13 | CI |
| O1–O4 | 11 | checklist |
| U1–U7 | 5.2, 6.3, 7, 12 | checklist |
| A1, E1, E2 | 12 | checklist |
| I1–I3 | 7.2, 14 | CI build + checklist |
| L1, L2 | 14.3, 7.6 | cargo-deny + `NOTICE` |
| X1, X2 | 1, 16 | review |
| K1 tắt được từng extra | 5.2 (1) | test khởi động |
| K2 extra không biết nhau | 4.1, 14.3 | cargo-deny |
| K3 thêm tính năng không sửa lõi | 5.2, 16 | review |
| K4 thêm ngôn ngữ | 5.2 (4), 16 | khi làm Go |
| K5 lõi không có Java | 5 | `grep -ri 'java\|jdtls\|maven' crates/fcard-core` phải rỗng (thêm vào `make check`) |
| G1–G13 | 14 | canary |

---

## 18. Rủi ro (xếp theo mức nguy hiểm)

| # | Rủi ro | Dấu hiệu | Giảm thiểu | Lối thoát |
|---|---|---|---|---|
| 1 | Folding không đủ cho focus khi chạy thật (đã đọc mã, chưa chạy) | CT1 đỏ; fold nhảy hoặc nháy khi gõ | đặt lại fold sau mỗi sửa (6.3 bước 4) | sửa fork `gpui-base` (Apache) thêm API "ẩn vùng"; hoặc góp ngược lên upstream |
| 2 | RAM nền của GPUI + wgpu + driver vượt ngân sách | đo ở M0 > 200 MB khi chưa mở gì | tắt tính năng `gpui-kit` không dùng; scrollback nhỏ | nới R1 (người dùng quyết) |
| 3 | Terminal là phần lớn nhất, dễ lỗi | M4 kéo dài | chép có ghi nguồn từ `gpui-terminal`; bản đầu bỏ mouse reporting | tạm cho Run mở terminal hệ thống (`xdg-terminal-exec`), làm terminal nhúng sau |
| 4 | API `gpui-kit` 0.x đổi nhanh | nâng phiên bản là vỡ | ghim `=0.12.0`; contract test CT1–CT5 | ở lại bản cũ |
| 5 | Thứ tự completion/`didChange` khác dự đoán | CT2 đỏ | lưới an toàn so Rope và gửi toàn văn | luôn gửi toàn văn trước mỗi request gợi ý (chậm hơn chút) |
| 6 | jdtls với project không có Maven (`demo/`) thiếu tính năng | gợi ý nghèo | — | chấp nhận; khuyên dùng Maven |
| 7 | Thời gian build (515 crate) làm chậm vòng lặp và CI | build sạch > 10 phút | cache CI, build tăng dần | — |
| 8 | Giả thuyết sản phẩm chưa đo | — | đưa focus lên sớm (M2), dùng thật một tuần sau M3 | điều chỉnh sản phẩm |

---

## 19. Lộ trình

Thứ tự đổi so với bản trước: **function focus lên trước jdtls**, vì nó chỉ cần tree-sitter và là giả thuyết chính cần thử sớm.

| Mốc | Nội dung | Xong khi (tiêu chí) | Quy mô |
|---|---|---|---|
| **M0 Hạ tầng + spike** (go/no-go) | `git init`, workspace rỗng đủ crate, lint, deny, Makefile, hook, CI, `AGENTS.md`, canary; app tối thiểu mở `demo/Account.java` trong editor `gpui-kit`; CT1–CT5; đo khởi động, RAM nền, độ trễ phím | canary đỏ đúng chỗ; CT1–CT5 xanh hoặc có lối thoát; P3, R1 (phần nền), P1 trong ngân sách | S–M |
| **M1 Lõi + tree** | Workspace, Documents (lưu an toàn, BOM/CRLF, bản sao khẩn cấp), editor host, tab, Navigation, Commands + khu nút, Settings, State, Problems, Outline, log; extra `tree` | D1–D7, F3, F5, F7, F8, P3, K1 | L |
| **M2 Focus + panel** | outline Java (tree-sitter), extra `focus`, extra `panel` | C2, P6, U7 (phần focus), U6 | M |
| **M3 Java ngữ nghĩa** | LSP client chung, extra `java`: gợi ý, hover, định nghĩa (gồm `jdt://`), diagnostics, quick fix, rename, format, workspace symbol, trạng thái | C1, C3, C4, C5, F1, F2, P5, P9, S2 | L |
| *Dùng thật một tuần* | người dùng dùng FCard cho việc thật | ghi nhận vấn đề | — |
| **M4 Terminal + Run** | extra `terminal` (`TaskHost`), extra `run`, stack trace bấm được | F6, P8, C6, S3 | L |
| **M5 Graph** | extra `graph` | U6, K2 (graph không biết panel) | M |
| **M6 Tìm kiếm + hoàn thiện** | extra `search` (tệp, `@`, `/`, `>`), zoom, khôi phục focus trong phiên, checklist phát hành | P7, U1, A1, R1 (đo toàn phần) | M |

---

## 20. Đã chốt (2026-12-03)

1. **Dòng 0 luôn hiện khi function focus**: chấp nhận, không sửa fork `gpui-base`.
2. **Thứ tự mốc**: M2 (focus) trước M3 (jdtls).
3. **Không hỏi tin cậy folder** (mục 10).
