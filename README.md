# ExtraIconFolder

Ứng dụng Rust cho Windows 10/11 x64 để đổi biểu tượng thư mục từ cửa sổ 640 × 640 px hoặc từ menu chuột phải của File Explorer.

## Cài và sử dụng

Tải `dist/ExtraIconFolder.exe` từ nhánh GitHub và chạy để cài. Thư mục mặc định là `%LOCALAPPDATA%\Programs\ExtraIconFolder`, thường nằm trên ổ C. Bộ cài tạo lối tắt trong Start và đăng ký menu cho tài khoản Windows hiện tại.

- **Thư viện** có 24 icon vẽ sẵn. Chọn thư mục đích, bộ icon hoặc thư mục con, tìm theo tên rồi bấm icon để xem trước. Ô tìm kiếm nhận từ khóa tiếng Việt có dấu và không dấu.
- **Tùy biến** tạo icon từ màu thư mục, ảnh bìa PNG hoặc JPEG và nhãn dán. Bấm **Áp dụng icon** để đổi icon thư mục, hoặc **Lưu mẫu** để dùng lại trong bộ **Mẫu đã lưu**.
- **Cài đặt** lưu thư mục icon cá nhân, quét lại thư viện và bật hoặc tắt mục chuột phải. Thư viện cá nhân hỗ trợ `.ico`, `.png`, `.jpg` và `.jpeg`.

Menu **Thay đổi Icon Thư mục** có ba lệnh mở ứng dụng, khôi phục icon gốc và làm mới icon. Trên Windows 11, menu nằm trong **Hiển thị thêm tùy chọn**.

### Khôi phục và làm mới

- **Khôi phục icon gốc** trả lại icon đã lưu trước khi ExtraIconFolder thay đổi thư mục.
- **Trả về mặc định** bỏ thiết lập icon riêng để dùng icon thư mục Windows. Có thể dùng **Khôi phục icon gốc** để lấy lại thiết lập đã lưu.
- **Làm mới icon** yêu cầu Explorer cập nhật icon thư mục đã chọn và thư mục cha, không cần khởi động lại Explorer.

Khi áp dụng, ExtraIconFolder ghi tệp icon ẩn và thông tin khôi phục cạnh `desktop.ini`. Các mục cấu hình khác trong tệp được giữ lại. Icon tùy chỉnh đi cùng thư mục khi di chuyển thư mục và các tệp ẩn của nó.

Cấu hình thư viện lưu tại `%LOCALAPPDATA%\ExtraIconFolder\settings.json` và mẫu tự tạo tại `%LOCALAPPDATA%\ExtraIconFolder\Custom Icons`. Gỡ ứng dụng qua **Cài đặt Windows → Ứng dụng đã cài đặt**. Bộ gỡ xóa chương trình, lối tắt và mục menu. Icon đã áp dụng vẫn nằm trong từng thư mục.

## Build

Cần Rust stable, MinGW-w64 x64 và NSIS 3.11 trở lên có đích `amd64-unicode`.

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --locked --release --target x86_64-pc-windows-gnu
makensis installer/ExtraIconFolder.nsi
```

Ứng dụng nằm tại `target/x86_64-pc-windows-gnu/release/ExtraIconFolder.exe` và bộ cài ở `dist/ExtraIconFolder.exe`. Chạy `cargo test --locked --release` trên Windows để kiểm tra ghép icon và cập nhật, đặt lại, khôi phục `desktop.ini`.

## Tham khảo

Vùng xem trước, thư viện tìm kiếm và cách kết hợp màu, ảnh bìa, nhãn dán tham khảo [trình tùy chỉnh thư mục của FolderIco](https://www.folderico.com/folder-icon-editor). Menu Explorer tham khảo [RightClick-Folder-Icon-Tools](https://github.com/ramdany7/RightClick-Folder-Icon-Tools/tree/32f228cd4a6f0e67602798cf0d39e840a6940b22) và lưới icon tham khảo [Folder Explorer](https://github.com/Cafunw/folder-explorer/tree/fc93e79bdfdb838e99dcea9d201e23b7331836f7). ExtraIconFolder có giao diện Win32 và bộ icon riêng.
