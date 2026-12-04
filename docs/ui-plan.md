# Cải thiện giao diện (2026-12-04)

Nguồn: `demo/note.md`, ảnh `docs/screenshots/*.png`. Phong cách: tối giản, icon trước chữ (chữ chỉ ở tooltip), material, gần như không margin.

## Đã chốt
| Điểm | Quyết định |
|---|---|
| Graph | Cột trái có thanh chuyển ngang `| Tree | Graph |` ở trên cùng; graph rời khỏi tab giữa |
| Tab quá nhiều | Cuộn ngang; tab đang chọn tự cuộn vào tầm nhìn; không tràn ra panel phải |
| Cỡ chữ | UI (cây, tab, panel, hub, status, Ctrl+P): 12px. Editor, terminal: 13px. Zoom nhân cả hai |
| Hub | Lưới icon ở góc dưới phải như cũ, tooltip = tên + phím; hẹp lại (~150px) |
| Icon | Lucide có sẵn trong `gpui-kit` (feature `assets`), không thêm crate |

## Thứ tự làm (mỗi nhóm một lần `make check`)
1. **Cỡ chữ và mật độ**: gốc 12/13px ở `fcard-core/src/workspace.rs` (`BASE_*`); bỏ padding/margin thừa ở tree, panel, tab, terminal tab. Dòng cây ~22px.
2. **Tab cuộn ngang**: `fcard-core/src/editor.rs`; nút đóng là icon `x`, chỉ hiện khi rê hoặc tab đang chọn.
3. **Hub thành lưới icon**: `fcard-core/src/hub.rs`; `Command` thêm trường icon (core contract), mỗi lệnh có hub chọn một icon Lucide.
4. **Cột trái nhiều view**: core cho slot `Left` nhận nhiều view có tên/icon, vẽ thanh chuyển `| Tree | Graph |`; extra `graph` đăng ký vào `Left` thay vì tab giữa. `graph` và `tree` vẫn không biết nhau.
5. **Graph trong cột hẹp**: bố cục node cho bề rộng ~300px; thêm node `.md`, `.txt` (mở như tệp).
6. **Chi tiết**: icon theo loại tệp trong cây; banner màu dịu hơn; status `■ ?` thành icon trạng thái jdtls có tooltip; panel phải với tệp không phải Java.

## Sau mỗi nhóm
Chụp lại ảnh cùng tên trong `docs/screenshots/` để so.
