# ExtraIconFolder

Ứng dụng Rust cho Windows 10/11 x64 để đổi biểu tượng thư mục từ cửa sổ 640 × 640 px hoặc từ menu chuột phải của File Explorer.

## Cài và sử dụng

1. Tải `dist/ExtraIconFolder.exe` từ nhánh GitHub và chạy để cài. Thư mục mặc định là `%LOCALAPPDATA%\Programs\ExtraIconFolder`, thường nằm trên ổ C. Bộ cài tạo lối tắt Start và đăng ký menu cho tài khoản Windows hiện tại.
2. Mở **ExtraIconFolder**. Trong tab **Thay đổi Icon**, chọn thư mục đích, chọn nguồn trong **Thư viện icon**, bấm một icon rồi bấm **Áp dụng icon**.
3. Bạn cũng có thể nhấp chuột phải vào thư mục và chọn **Thay đổi Icon Thư mục**. Trên Windows 11, mục này nằm trong **Hiển thị thêm tùy chọn**.
4. Tab **Cài đặt** có nút chọn thư mục icon cá nhân và nút bật hoặc gỡ mục menu chuột phải.

Ứng dụng có 12 icon vẽ sẵn. Thư mục icon cá nhân hỗ trợ `.ico`, `.png`, `.jpg` và `.jpeg`. Các thư mục con chứa ảnh xuất hiện riêng trong danh sách chọn. Ảnh PNG hoặc JPEG được chuyển thành tệp ICO nhiều kích thước khi áp dụng.

**Khôi phục icon cũ** đưa biểu tượng của thư mục về trạng thái trước lần áp dụng đầu tiên. ExtraIconFolder ghi tệp icon ẩn và thông tin khôi phục cạnh `desktop.ini`, giữ các mục cấu hình khác trong tệp. Icon tùy chỉnh đi cùng thư mục khi di chuyển thư mục và các tệp ẩn của nó.

Windows lưu cấu hình icon cá nhân tại `%LOCALAPPDATA%\ExtraIconFolder\settings.json`. Bạn có thể gỡ ứng dụng qua **Cài đặt Windows → Ứng dụng đã cài đặt**. Bộ gỡ xóa chương trình, lối tắt và mục menu. Icon đã áp dụng vẫn nằm trong từng thư mục.

## Build

Cần Rust stable và NSIS 3.11 trở lên có đích `amd64-unicode`. Với đích GNU, dùng MinGW-w64 x64.

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
makensis installer/ExtraIconFolder.nsi
```

Ứng dụng nằm tại `target/x86_64-pc-windows-gnu/release/ExtraIconFolder.exe` và bộ cài ở `dist/ExtraIconFolder.exe`. Chạy `cargo test --locked --release` trên Windows để kiểm tra cách cập nhật và khôi phục `desktop.ini`.

## Tham khảo

Ý tưởng mở công cụ từ menu thư mục và áp dụng icon lấy từ [RightClick-Folder-Icon-Tools](https://github.com/ramdany7/RightClick-Folder-Icon-Tools/tree/32f228cd4a6f0e67602798cf0d39e840a6940b22). Cách trình bày lưới icon và phần cài đặt tham khảo [Folder Explorer](https://github.com/Cafunw/folder-explorer/tree/fc93e79bdfdb838e99dcea9d201e23b7331836f7). ExtraIconFolder dùng giao diện Win32 và bộ icon riêng.
