# FCard Editor: tiêu chí hệ thống (bản nháp 2026-12-03)

Tài liệu này trả lời câu hỏi "hệ thống thế nào thì đạt". Thiết kế (`editor-architecture.md`) phải chỉ ra được nó đáp ứng từng tiêu chí ra sao; mã nguồn và test phải kiểm chứng được.

Quy ước:
- **Mã** (`D1`, `P2`…) để thiết kế và test trích dẫn.
- **Mức**: `Must` = không đạt thì không phát hành; `Should` = nên đạt, được hoãn nếu ghi rõ lý do.
- **Kiểm bằng**: cách đo cụ thể. Tiêu chí không đo được thì chưa phải tiêu chí.

Các ngưỡng số là đề xuất ban đầu, người dùng duyệt ở mục 18.

## 1. Toàn vẹn dữ liệu (D): không bao giờ mất code

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| D1 | Lưu là nguyên tử: crash hoặc mất điện giữa lúc lưu không làm tệp hỏng hay rỗng | Must | Ghi tệp tạm, `fsync`, rồi `rename`; test kill process giữa lúc ghi |
| D2 | Không ghi đè thay đổi từ bên ngoài mà không hỏi | Must | Test: sửa tệp bằng tool khác rồi lưu trong FCard → phải hiện hộp hỏi |
| D3 | Không mất thay đổi chưa lưu khi đóng tab, đóng app, hay app crash | Must | Hỏi khi đóng; autosave; **bản sao khẩn cấp** của buffer bẩn vào `~/.local/state/fcard/backup/`, lần mở sau đề nghị khôi phục |
| D4 | Xóa từ FCard luôn khôi phục được | Must | Xóa = đưa vào thùng rác; không có lệnh xóa hẳn |
| D5 | Sửa trên nhiều tệp (rename symbol) áp toàn bộ hoặc không áp gì, và hoàn tác được | Must | Test: một tệp đích không ghi được → không tệp nào bị đổi |
| D6 | Không đổi mã hóa hay kiểu xuống dòng của tệp | Must | Tệp CRLF, tệp có BOM: mở rồi lưu → khác biệt chỉ ở dòng đã sửa |
| D7 | Tệp nhị phân hoặc quá lớn không bị mở để sửa | Must | Thử với `.class`, `.jar`, tệp 50 MB |

## 2. Độ phản hồi (P): gõ phím không bao giờ phải chờ

| Mã | Tiêu chí | Ngưỡng | Mức | Kiểm bằng |
|---|---|---|---|---|
| P1 | Từ phím bấm tới chữ hiện trên màn hình | p99 < 16 ms (60 Hz) | Must | Đo trong app (log thời gian khung), tệp 5.000 dòng |
| P2 | Main thread không bao giờ làm I/O (đĩa, process, mạng) | 0 lần | Must | Rà mã; luật lint cấm `std::fs`/`std::process` trong module UI (mục 16) |
| P3 | Khởi động tới khi cửa sổ dùng được (gõ được vào tệp đang mở lại) | ≤ 1 s (không tính jdtls); cửa sổ hiện ≤ 500 ms | Must | Đo bằng log, lần khởi động thứ hai trở đi |
| P4 | Mở tệp 10.000 dòng | < 150 ms | Should | Đo |
| P5 | Popup gợi ý sau khi gõ `.` (jdtls đã sẵn sàng) | < 300 ms trung vị | Should | Đo trên project Maven mẫu |
| P6 | Chuyển hàm (function focus) | < 100 ms | Must | Đo |
| P7 | Ctrl+P tìm tệp trên project 10.000 tệp | < 100 ms mỗi phím | Should | Đo |
| P8 | Terminal in 100.000 dòng (`seq 100000`) không làm treo UI | UI vẫn phản hồi | Must | Thử tay |
| P9 | Editor dùng được ngay khi jdtls còn đang khởi động | Không chặn | Must | Mở folder lớn, gõ ngay |

## 3. Tài nguyên (R)

| Mã | Tiêu chí | Ngưỡng | Mức |
|---|---|---|---|
| R1 | RAM (RSS) của FCard, không tính jdtls và chương trình đang Run; đo với 10 tab, 2 terminal đầy scrollback | ≤ 300 MB | Must |
| R2 | CPU khi rảnh (không gõ, không có output) | ~0 %, không có vòng lặp chờ bận | Must |
| R3 | Không rò rỉ: mở/đóng 100 tab, 20 terminal | RAM quay về gần mức ban đầu | Should |
| R4 | jdtls: một instance cho mỗi project; giới hạn heap được (`-Xmx`, mặc định 1 GB) | | Must |

## 4. Bền vững và phục hồi (F): app không chết vì thứ bên ngoài

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| F1 | jdtls chết, treo, hoặc trả dữ liệu sai thì app vẫn chạy; tự khởi động lại; editor vẫn sửa và lưu được | Must | `kill -9` jdtls giữa lúc gõ |
| F2 | Request tới jdtls có timeout; không chờ vô hạn | Must | jdtls giả không trả lời |
| F3 | `settings.json` hoặc `session.json` hỏng thì dùng mặc định, báo lỗi, không crash | Must | Test với JSON hỏng |
| F4 | Không `panic` ở đường chạy thường; lỗi đi lên dưới dạng `Result` và hiện thành thông báo | Must | Lint cấm `unwrap`, `expect`, `panic!`, index trực tiếp (mục 16) |
| F5 | Nếu vẫn panic: ghi log + backup buffer bẩn (D3) trước khi thoát | Must | Panic hook; test cố tình panic |
| F6 | Thoát app không để lại process mồ côi (jdtls, shell, JVM của Run) | Must | `pgrep -f jdtls`, `pgrep java` sau khi thoát, kể cả khi bị `kill` |
| F7 | Sự kiện tệp dồn dập (git checkout 1.000 tệp) không làm treo hay mất đồng bộ | Must | Thử `git checkout` nhánh khác |
| F8 | Folder không đọc được, symlink vòng, tệp bị xóa khi đang mở: xử lý êm | Must | Thử từng trường hợp |

## 5. Đúng đắn (C)

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| C1 | Đổi vị trí UTF-8 ↔ UTF-16 đúng với mọi ký tự (có dấu, emoji, CJK) | Must | Test thuộc tính (proptest) |
| C2 | Function focus luôn hiện đúng hàm sau mọi kiểu sửa (gõ trong hàm, chèn import, dán khối, undo) | Must | Test map range + thử tay |
| C3 | Buffer FCard và bản jdtls đang giữ luôn khớp | Must | Chế độ debug: so định kỳ nội dung hai bên |
| C4 | Edit nhận từ jdtls (completion, format, rename, quick fix) áp đúng chỗ | Must | Test với dữ liệu ghi lại từ jdtls thật |
| C5 | Tách khung LSP (`Content-Length`) đúng với dữ liệu bị cắt, dính, có UTF-8 nhiều byte | Must | Fuzz test |
| C6 | Nhận diện stack trace đúng, không mở nhầm tệp | Should | Test với mẫu output thật của Maven và Java |

## 6. Bảo mật và riêng tư (S)

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| S1 | FCard không tự gửi gì ra mạng: không telemetry, không tự cập nhật | Must | Rà phụ thuộc; theo dõi kết nối (`ss -p`) khi dùng |
| S2 | Không chạy lệnh nào của project (Maven, script) khi người dùng chưa bấm Run/Test hay gõ trong terminal | Must | Mở project lạ: chỉ jdtls chạy. Ghi rõ: jdtls import Maven có thể tải thư viện từ mạng |
| S3 | Gọi process bằng danh sách tham số, không ghép chuỗi qua shell | Must | Rà mã; lint |
| S4 | Thông tin nhạy cảm (nội dung tệp) không bị ghi vào log mặc định | Should | Log chỉ ghi đường dẫn và sự kiện; nội dung LSP chỉ khi bật trace |
| S5 | Phụ thuộc không có lỗ hổng đã công bố | Must | `cargo deny check advisories` trong cổng kiểm tra |

## 7. Bảo trì được (M)

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| M1 | Hướng phụ thuộc một chiều: UI → model → IO; logic thuần không biết GPUI, không làm I/O | Must | **Trình biên dịch ép**: tách crate (mục 16) |
| M2 | Mã riêng cho Java chỉ nằm ở vài chỗ đã biết (khởi động server, chọn lệnh Run, nhận diện main/test) | Must | Liệt kê trong thiết kế; rà khi review |
| M3 | Thêm Go/Rust sau này không phải sửa editor, terminal, graph | Should | Thiết kế chỉ ra điểm cắm; **chưa làm lớp trừu tượng** khi chưa có ngôn ngữ thứ hai |
| M4 | Module sâu: giao diện nhỏ, che phần phức tạp; không có module chỉ chuyển tiếp lời gọi | Should | Review |
| M5 | Hàm và tệp có giới hạn độ dài, độ phức tạp | Must | Clippy `too_many_lines`, `cognitive_complexity` (mục 16) |
| M6 | Phụ thuộc ít, ghim phiên bản, có lý do | Must | `Cargo.lock` commit; mỗi crate mới ghi lý do trong thiết kế |

## 8. Kiểm thử được (T)

| Mã | Tiêu chí | Mức |
|---|---|---|
| T1 | Toàn bộ logic thuần (pos, range, run command, stack trace, fuzzy, gộp folder, symbol) test được không cần cửa sổ | Must |
| T2 | LSP client test được với một jdtls giả (đọc kịch bản từ tệp) | Must |
| T3 | Hàm phân tích dữ liệu vào (khung LSP, JSON setting, output terminal, stack trace) có fuzz hoặc proptest | Must |
| T4 | Có bộ kiểm tra tay (checklist) cho UI theo từng mốc, chạy trước mỗi lần phát hành | Must |
| T5 | Ngưỡng độ phủ test của crate logic chỉ được tăng, không giảm | Should |

## 9. Quan sát được (O): khi lỗi thì biết vì sao

| Mã | Tiêu chí | Mức |
|---|---|---|
| O1 | Log có mức độ, xoay vòng, ở `~/.local/state/fcard/log/` | Must |
| O2 | Bật được trace toàn bộ tin nhắn LSP (setting hoặc biến môi trường) | Must |
| O3 | Thanh trạng thái luôn cho biết jdtls đang ở trạng thái nào và vì sao lỗi | Must |
| O4 | Panic để lại báo cáo (backtrace, phiên bản) đủ để tái hiện | Must |

## 10. Trải nghiệm (U)

| Mã | Tiêu chí | Mức |
|---|---|---|
| U1 | Mọi lệnh đều làm được bằng bàn phím; mọi nút đều có phím tắt và hiện phím tắt khi rê chuột | Must |
| U2 | Giao diện tiếng Anh, không có chú thích giải thích; trạng thái thể hiện bằng highlight trong list | Must |
| U3 | Nút lệnh chỉ nằm ở khu nút tập trung (4 dòng) | Must |
| U4 | Thao tác chậm (jdtls khởi động, Run, tìm text) luôn có chỉ báo đang chạy và hủy được | Must |
| U5 | Thông báo lỗi nói việc người dùng làm được tiếp theo, không chỉ nói lỗi | Should |
| U6 | Vị trí node trong graph và thứ tự danh sách ổn định giữa các lần mở | Must |
| U7 | Function focus luôn cho thấy có code bị ẩn và có lỗi ở vùng ẩn | Must |

## 11. Truy cập được (A)

| Mã | Tiêu chí | Mức |
|---|---|---|
| A1 | Cỡ chữ đổi được, giao diện co theo | Must |
| A2 | Độ tương phản chữ/nền tối thiểu 4.5:1 ở cả theme sáng và tối | Should |
| A3 | Không truyền đạt thông tin chỉ bằng màu (lỗi có cả biểu tượng) | Should |
| A4 | Trình đọc màn hình | Không cam kết: GPUI trên Linux chưa hỗ trợ. Ghi rõ là giới hạn |

## 12. Nền tảng (E)

| Mã | Tiêu chí | Mức |
|---|---|---|
| E1 | Chạy trên Linux Wayland (Hyprland/Omarchy), GPU có Vulkan | Must |
| E2 | Màn hình HiDPI và tỷ lệ phóng không nguyên (1.25, 1.5) hiển thị sắc nét | Must |
| E3 | X11 | Should |
| E4 | macOS, Windows | Không làm |
| E5 | IME tiếng Việt (fcitx5) | Sau, ghi là giới hạn đã biết |

## 13. Cài đặt và phát hành (I)

| Mã | Tiêu chí | Mức |
|---|---|---|
| I1 | Một binary; `cargo build --release` từ repo sạch là chạy được | Must |
| I2 | Build tái lập được: `Cargo.lock` và phiên bản toolchain ghim (`rust-toolchain.toml`) | Must |
| I3 | Không đòi cài jdtls riêng nếu đã có bản kèm `redhat.java`; báo rõ khi không tìm thấy | Must |
| I4 | Gói Arch (PKGBUILD) để hiện trong launcher | Should |

## 14. Giấy phép (L)

| Mã | Tiêu chí | Mức |
|---|---|---|
| L1 | Mọi phụ thuộc có giấy phép cho phép (MIT, Apache-2.0, BSD, ISC, Zlib…); **không GPL/AGPL** | Must, `cargo deny check licenses` |
| L2 | Không chép mã của Zed (GPL/AGPL); chép từ dự án MIT/Apache thì ghi nguồn | Must |

## 15. Phạm vi (X): những gì hệ thống **không** được trở thành

| Mã | Tiêu chí | Mức |
|---|---|---|
| X1 | Không AI, không plugin, không debugger, không git, không Gradle | Must |
| X2 | Tính năng mới phải trả lời được: hỗ trợ việc "code có gợi ý" hay "chạy project"? Không thì không thêm | Must |

## 15b. Lõi và phần mở rộng (K): một lõi, các tính năng xoay quanh

Người dùng yêu cầu 2026-12-03: thiết kế phải linh hoạt, theo triết lý **Core + Extras**.

| Mã | Tiêu chí | Mức | Kiểm bằng |
|---|---|---|---|
| K1 | Mỗi tính năng (extra) tắt được mà app và các extra khác vẫn chạy | Must | Test khởi động với từng extra bị tắt |
| K2 | Extra không phụ thuộc trực tiếp vào extra khác; chỉ nói chuyện qua hợp đồng của lõi | Must | `cargo deny` (luật `wrappers`) chặn khi biên dịch |
| K3 | Thêm một tính năng mới không phải sửa lõi, trừ khi cần một hợp đồng mới (khi đó phải duyệt thiết kế) | Must | Review; công thức ở thiết kế mục 16 |
| K4 | Thêm một ngôn ngữ (Go, Rust) = thêm một extra cài hợp đồng ngôn ngữ; không sửa focus, panel, graph | Should | Thiết kế chỉ ra; kiểm chứng khi làm Go |
| K5 | Lõi không chứa gì riêng cho Java | Must | Rà mã: tìm `java`, `jdtls`, `maven` trong lõi phải ra rỗng |
| K6 | Lõi ổn định: hợp đồng chỉ thêm, không đổi nghĩa; đổi thì cập nhật mọi extra trong cùng commit | Should | Review |

## 16. Quy trình làm cùng agent (G): áp dụng tinh thần `go-agent-guardrails` cho Rust

Ý tưởng của skill: **lựa chọn sai bị máy chặn trước khi người phải đọc**, qua bốn lớp: linter → một cổng kiểm tra duy nhất → hook (commit và `Stop` của Claude Code) → CI. Kèm `AGENTS.md` nói luật, và cấm agent sửa chính các tệp hàng rào.

Dự án là Rust nên dùng công cụ tương đương. Skill `rust-agent-guardrails` có sẵn và khớp hơn; dùng nó khi dựng hạ tầng.

| Ý trong skill Go | Tương đương Rust cho FCard | Mã |
|---|---|---|
| `golangci-lint` nhiều nhóm luật, hiện hết lỗi | Bảng `[lints]` trong `Cargo.toml`, `cargo clippy -- -D warnings`; nhóm `pedantic` có chọn lọc | G1 |
| `forbidigo` cấm `panic`, `os.Exit`, `fmt.Print`, `time.Sleep` | Clippy: `unwrap_used`, `expect_used`, `panic`, `indexing_slicing`, `print_stdout`, `print_stderr`, `exit`, `dbg_macro`, `todo`, `unimplemented` = deny (trừ `main.rs` và test); `disallowed_methods` cấm `std::thread::sleep`, `std::fs::*` và `std::process::*` trong crate UI | G2 |
| `depguard` + `internal/`: kiến trúc thành lỗi biên dịch | **Tách workspace thành crate**: `fcard-logic` (thuần, không phụ thuộc gpui, không I/O), `fcard-io` (fs, process, LSP, PTY), `fcard-app` (GPUI). Import sai chiều thì không biên dịch được | G3 |
| `nolintlint`: mọi `//nolint` phải có tên và lý do | Dùng `#[expect(clippy::x, reason = "...")]`, cấm `#[allow]` (`clippy::allow_attributes`, `allow_attributes_without_reason` = deny) | G4 |
| `gomodguard` chặn thư viện không mong muốn | `cargo-deny`: `bans` (crate cấm, trùng phiên bản), `licenses` (L1), `advisories` (S5) | G5 |
| `funlen`, `gocognit`, `nestif` | Clippy `too_many_lines`, `cognitive_complexity`, `too_many_arguments`, `excessive_nesting`; ngưỡng trong `clippy.toml`, chỉ được siết | G6 |
| `make check` = một cổng chung | `make check` (máy chưa có `just`; `make` có sẵn): `cargo fmt --check` → `clippy` → `cargo test` → `cargo deny check` | G7 |
| `make ci`: thêm fuzz, coverage, vuln | `make ci`: thêm `cargo fuzz` (khung LSP, stack trace), `cargo llvm-cov` với ngưỡng, `cargo build --release` | G8 |
| Hook `pre-commit` trong `.githooks/` | Giống hệt, chạy `make check` | G9 |
| Hook `Stop` của Claude Code chặn báo xong khi cổng đỏ | Giống hệt | G10 |
| `permissions.deny` cấm sửa tệp hàng rào, cấm `--no-verify` | Giống hệt, thêm `Cargo.toml` mục `[lints]`, `clippy.toml`, `deny.toml`, `rust-toolchain.toml` | G11 |
| `AGENTS.md` + `CLAUDE.md` nhập nó | Giống hệt, viết luật theo kiến trúc FCard | G12 |
| Thử canh gác: tệp cố tình sai phải bị bắt | Tệp `canary.rs` có `unwrap`, index trực tiếp, `#[allow]` không lý do, `fs::read` trong crate UI, import `gpui` trong `fcard-logic` | G13 |
| Kỹ thuật bánh răng cho repo cũ | Không cần: app là dự án mới. Extension JS cũ giữ nguyên, nằm ngoài cổng | — |

Lưu ý so với skill:
- Thư mục FCard **chưa là Git repo**: hook commit cần `git init` trước.
- Có GitHub (đã chốt): GitHub Actions chạy `make ci` cho mỗi push và pull request; bật branch protection cho `main`.
- Phần UI của GPUI khó test tự động; hàng rào mạnh nhất ở đây là G3 (đẩy mọi logic xuống crate thuần, nơi test và lint ép được).

## 17. Truy vết

Mỗi mục trong thiết kế ghi các mã tiêu chí nó đáp ứng. Mỗi tiêu chí `Must` phải có ít nhất một trong: test tự động, luật lint, hoặc dòng trong checklist kiểm tra tay. Tiêu chí không có chỗ nào kiểm thì coi như chưa đạt.

## 18. Đã duyệt (2026-12-03)

- Khởi động ≤ 1 s (P3), RAM ≤ 300 MB (R1, nâng lên `Must`).
- Có GitHub: dùng GitHub Actions làm lớp CI (lớp 4 của hàng rào).
- Thêm nhóm K: lõi và phần mở rộng.
- Các mức `Must`/`Should` còn lại giữ nguyên.
