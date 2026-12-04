# FCard: tài liệu bàn giao

## Ý tưởng
IDE lấy **hàm** làm trung tâm thay vì tệp, để giảm nhiễu và tăng tập trung (giả thuyết, chưa đo).

## Yêu cầu của người dùng
- **Trang đồ thị:** tên class và thuộc tính ở giữa, các hàm xung quanh.
- **Trang editor:** chỉ tập trung vào hàm đang chọn; hiện thêm thuộc tính và các hàm khác (chỉ tên và type).
- **Graph focus:** duyệt bằng graph, chỉ hiện con của folder đang đứng.
- Vẫn có **cây thư mục và sửa tệp truyền thống**.
- **Editor riêng** (VS Code cồng kềnh), chỉ lo **code có gợi ý** và **chạy được project**. Không AI, không tính năng mở rộng khác.
- Java trước (chỉ Maven); Go và Rust sau.
- Giao diện tiếng Anh, không chú thích; đánh dấu bằng highlight trong list.

## Tài liệu
- `docs/editor-architecture.md`: thiết kế (GPUI qua `gpui-kit` 0.12, Core + Extras; lộ trình mục 19, đã chốt mục 20).
- `docs/criteria.md`: tiêu chí có mã (`D1`, `P3`, `K2`…).
- `docs/checklist.md`: thử tay trước khi phát hành (T4), kèm kết quả lần gần nhất.
- `AGENTS.md`: luật cho agent. `NOTICE`: ghi nguồn bên thứ ba.

## Trạng thái (2026-12-04)
M0–M6 xong phần mã, `make check` xanh (178 test). Chạy: `cd app && cargo run --release -p fcard-app -- <folder>`. Test dùng `app/testdata/`, không dùng `demo/` (bị gitignore, để thử tay).

| Mốc | Có gì |
|---|---|
| M0–M1 | lõi: extra contract, lưu an toàn, bản sao khẩn cấp, watcher, phiên, khu nút; extra `tree` |
| M2 | outline Java (tree-sitter), function focus (Alt+F), panel class |
| M3 | jdtls: gợi ý, hover, định nghĩa (gồm `jdt://`), lỗi, rename F2, format, quick fix Ctrl+., tự thêm import |
| M4 | terminal (`alacritty_terminal`), Run F5 / Stop / Test Ctrl+F5, stack trace bấm được |
| M5 | Graph Alt+G |
| M6 | Ctrl+P (tệp, `@` symbol, `/` chữ, `>` lệnh), zoom Ctrl+= / - / 0 |

Đo được: khung đầu 132 ms (khởi động ấm); RSS 199 MB với 10 tab + 2 terminal (R1 ≤ 300 MB); P6 1,7–2,7 ms; P7 3,6 ms / 10.000 tệp; `seq 100000` 50 ms (đều release).

## Giới hạn đã biết
- F7: `git checkout` có lần không cập nhật tab (người dùng gặp, test không tái hiện; tạm bỏ qua).
- Graph: chưa chấm đỏ theo lỗi, chọn class chưa cập nhật panel, chưa đi bằng phím mũi tên, mỗi tệp chỉ hiện type đầu tiên.
- Ctrl+P chưa tô ký tự khớp.
- jdtls nhận cả văn bản mỗi lần sửa; một lần sửa nhiều vị trí tạo nhiều bước undo; Back tới tab `jdt://` đã đóng báo lỗi.
- Run: chưa có dropdown khi nhiều `main`; "tệp chạy lần trước" cần đang mở; output rất lớn có thể mất vài dòng cuối khi tiến trình thoát.
- Terminal: chưa có mouse reporting; phím giữ lại cho app là danh sách cố định.
- Lệch thiết kế: keymap chỉ áp lúc khởi động; `session.json` đọc trên main trước khi mở cửa sổ; mũi tên gập ở gutter vẫn hiện khi focus.
- Test đo P6 (bản debug, ngưỡng 50 ms) có thể đỏ khi máy bận hoặc ở `power-saver`.
- CI chưa chạy lần nào (chưa có GitHub remote).

## Go và Rust (sau này, chưa kiểm chứng)
- Hàm nằm ngoài khai báo kiểu và rải nhiều tệp: gom theo kiểu, mỗi hàm nhớ tệp nguồn.
- Node trung tâm: struct/interface/trait; hàm tự do thuộc package (Go) hoặc module (Rust).
- Rust: nhóm theo khối `impl`; hàm sinh từ macro/`derive` không có mã nguồn; `#[cfg]` có thể ẩn hoặc trùng hàm.
- Server: `gopls`, `rust-analyzer`.
