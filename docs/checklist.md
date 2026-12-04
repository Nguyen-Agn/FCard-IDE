# Checklist thử tay trước khi phát hành (T4)

Chạy trên bản release, project là một bản sao của `demo/` (Maven):
```sh
cd app && cargo build --release && ./target/release/fcard /tmp/demo-copy
```

Mỗi dòng ghi tiêu chí nó kiểm. Đánh dấu `[x]` khi qua, ghi ngày và máy ở cuối.

## Nền tảng [E1, E2]
- [x] Wayland (Hyprland): cửa sổ mở, chữ sắc nét ở tỷ lệ 1.0 và 1.25/1.5. (4/12/2026)
- [x] Mở lại lần hai: cửa sổ ≤ 1s, gõ được ≤ 500ms; đọc `perf first_frame_ms` và `perf doc_ready_ms` trong `~/.local/state/fcard/log/` [P3]. (first_frame = 132, doc_ready=139) (4/12/2026) 

## Tệp và lưu [D1–D7, F7, F8]
- [x] Sửa tệp bằng `vim` trong lúc FCard có bản chưa lưu, rồi Ctrl+S trong FCard: hiện hộp hỏi [D2]. (không hỏi, tự động đồng bộ với bản mới) (4/12/2026)
  - Chuyển sang cửa sổ khác thì FCard tự lưu trước (autosave), nên thử lại không rời cửa sổ: trong terminal của FCard gõ `sleep 10 && echo '// x' >> <tệp>`, bấm vào editor, gõ vài chữ (không lưu), đợi 10 s → banner "changed on disk"; Ctrl+S → hộp hỏi.
- [x] Sửa rồi `kill -9` FCard; mở lại: đề nghị khôi phục bản sao khẩn cấp [D3]. (04/12/2026)
- [x] Xóa tệp trong cây: tệp vào thùng rác (`~/.local/share/Trash`) [D4]. (Fail, không có ở Trash)
  - `to_trash` và `Thing to delete` (11:00–11:01) có trong `~/.local/share/Trash/files/` (kèm `.trashinfo`); kiểm lại bằng `ls ~/.local/share/Trash/files`.
- [x] Tệp CRLF và tệp có BOM: sửa một dòng, lưu, `git diff` chỉ khác dòng đó [D6]. (04/12/2026)
- [ ] Mở `.class`, `.jar`, tệp 50 MB: không mở để sửa [D7].
- [ ] `git checkout` sang nhánh đổi nhiều tệp: không treo, cây và tab cập nhật [F7].
- [x] Xóa tệp đang mở bằng terminal ngoài: không crash [F8]. (Không crash và báo deleted 4/12/2026)

## Java [P9, F1, S2, O3]
- [x] Mở project và gõ ngay khi trạng thái còn `Java: starting`: editor không chặn [P9]. (04/12/2026)
- [x] `pkill -9 -f jdtls` giữa lúc gõ: vẫn sửa và lưu được, trạng thái báo lỗi rồi tự khởi động lại [F1, O3]. (không báo lỗi, nhưng vẫn tái khởi động 04/12/2026)
- [x] Mở project lạ: `pgrep -af mvn` rỗng cho tới khi bấm Run [S2]. (Trống, khi chạy run fail cũng trống. 04/12/2026)
- [x] Gợi ý sau `.`, hover, đi tới định nghĩa, F2 rename, Ctrl+. quick fix, Ctrl+Shift+I format. (04/12/2026)

## Focus, panel, graph [C2, U6, U7]
- [x] Alt+F trong một hàm: chỉ hiện hàm, banner báo số dòng ẩn; có lỗi ở vùng ẩn thì banner báo [U7]. (04/12/2026)
- [x] Trong focus: gõ, dán khối, Ctrl+Z, thêm import bằng gợi ý: vẫn đúng hàm [C2]. (vẫn đúng đảm bảo đúng, nhưng lại thoát focus khi import. 04/12/2026)
- [x] Đóng app khi đang focus, mở lại: focus được khôi phục.
- [x] Alt+G: vị trí các node giống nhau giữa hai lần mở [U6]; bấm hàm mở focus; Backspace lên một cấp. (4/12/2026)

## Terminal và Run [P8, F6]
- [x] `seq 100000` trong terminal: UI vẫn phản hồi [P8]. (đo = 10^7, 4/12/2026)
- [x] `htop`, `vim`, `lazygit` chạy đúng trong terminal. (4/12/2026)
- [x] F5 chạy `main`, Shift+F5 dừng, Ctrl+F5 chạy test; Ctrl+click dòng stack trace mở đúng tệp. (4/12/2026)
- [x] Thoát app (cả `kill -9`): `pgrep -f jdtls; pgrep java; pgrep -P <pid cũ>` đều rỗng [F6]. (4/12/2026)

## Tìm kiếm và zoom [P7, U1, A1]
- [x] Ctrl+P: tên tệp, `@` symbol (cả lúc jdtls chưa sẵn sàng: tìm trong tệp đang mở), `/` chữ, `>` lệnh; ↑/↓, Enter, Esc. (4/12/2026)
- [x] Mọi nút của khu nút có phím tắt và tooltip hiện phím [U1]. (4/12/2026)
- [x] Ctrl+= / Ctrl+- / Ctrl+0: chữ và giao diện co theo; mức zoom còn sau khi mở lại [A1].

## Tài nguyên [R1, R2, R3]
- [x] Mở 10 tab, 2 terminal đầy scrollback (`seq 10000` mỗi cái), rồi đo RSS (không tính jdtls và Run): `ps -o rss= -p "$(pgrep -x fcard)"` ≤ 300.000 KB [R1]. (đo = 198780, 04/12/2026)
- [x] Không gõ 30 s: `top -p "$(pgrep -x fcard)"` ~0 % CPU [R2]. (04/12/2026)
- [ ] Mở/đóng 100 tab, 20 terminal: RSS về gần mức ban đầu [R3].

## Kết quả
| Ngày | Máy | Ghi chú |
|---|---|---|
