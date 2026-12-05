<div align="center">

# FCard

**Trình soạn thảo Java lấy _hàm_ làm trung tâm.**
Nhìn một hàm thay vì cả tệp, duyệt project bằng đồ thị, nhanh và gọn.

Rust · GPUI · jdtls

</div>

![FCard](docs/images/screenshot.png)

## Có gì

- **Function focus**: chỉ hiện hàm đang làm. Buffer vẫn là cả tệp, nên gợi ý code, import và lỗi vẫn chạy đúng.
- **Graph**: đồ thị liên kết giữa class, hàm, ghi chú và thư mục. Bấm để đi tới, bấm đúp để mở; có ô tìm node.
- **Java qua jdtls**: gợi ý, hover, đi tới định nghĩa, lỗi, đổi tên, format, quick fix.
- **Chạy project**: Maven hoặc Java thuần. Stack trace bấm được.
- **Terminal, cây thư mục, Ctrl+P** (tệp, `@` symbol, `/` chữ, `>` lệnh).
- **Theme**: FCard Paper / Graphite và Ayu Light / Mirage / Dark.

| Function focus | Graph |
|---|---|
| ![Function focus](docs/images/func_focus.png) | ![Graph](docs/images/graph_focus.png) |

## Bắt đầu

Cần: Rust (toolchain tự cài theo `rust-toolchain.toml`), `rg` (ripgrep) cho tìm kiếm. Để có tính năng Java: Java 21 trở lên và jdtls.

```sh
cd app
cargo run --release -p fcard-app -- <thư-mục-project>
```

FCard tìm jdtls theo thứ tự: setting `java.jdtls.path` → biến `FCARD_JDTLS` → extension Java của VS Code → `/usr/share/java/jdtls`. Không có jdtls thì editor, focus, graph và terminal vẫn chạy.

## Phím tắt

| Việc | Phím |
|---|---|
| Tìm tệp / lệnh | `Ctrl+P` / `Ctrl+Shift+P` |
| Focus hàm ↔ cả tệp | `Alt+F` (thoát: `Esc`) |
| Graph bên cạnh / toàn project | `Alt+G` / `Alt+Shift+G` |
| Chạy / dừng / chạy test | `F5` / `Shift+F5` / `Ctrl+F5` |
| Lùi / tiến | `Alt+←` / `Alt+→` |
| Lưu / đóng tab / mở thư mục | `Ctrl+S` / `Ctrl+W` / `Ctrl+O` |
| Đổi tên symbol / format | `F2` / `Ctrl+Shift+I` |
| Terminal mới / chuyển tới terminal | ``Ctrl+Shift+` `` / ``Ctrl+` `` |
| Settings | `Ctrl+,` |
| Zoom | `Ctrl+=` / `Ctrl+-` / `Ctrl+0` |

Mọi phím đổi được trong `settings.toml`.

## Cài đặt

`Ctrl+,` mở trang Settings: công tắc, nút `−` / `+` và danh sách theme. Nút **Open TOML** mở `~/.config/fcard/settings.toml`, mỗi mục có một dòng `#` giải thích. Trang chỉ ghi giá trị bạn đổi, comment được giữ nguyên.

```toml
[editor]
# "system" (follows the OS), "light", "dark", "ayu-light", "ayu-mirage", "ayu-dark".
theme = "ayu-mirage"
```

Nếu còn `settings.json` cũ, lần chạy đầu app chuyển nó sang `settings.toml` và giữ file cũ.

Xóa một khóa để về mặc định. Lưu là áp dụng ngay, riêng `keymap` cần mở lại app. Màu sửa được trong `~/.config/fcard/theme.json` (cùng định dạng `app/themes/fcard.json`).

## Phát triển

```sh
make check   # fmt, clippy, test, deny
```

Thiết kế: [`docs/editor-architecture.md`](docs/editor-architecture.md).

## Giấy phép

MIT, xem [`LICENSE`](LICENSE).
