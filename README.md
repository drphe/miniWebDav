# ExtraIcon

Ứng dụng Rust cho Windows 10/11 x64 để đổi biểu tượng thư mục từ cửa sổ 1040 × 640 px hoặc từ menu chuột phải của File Explorer.

## Cài và sử dụng

Tải `dist/ExtraIcon.exe` từ nhánh GitHub và chạy để cài. Thư mục mặc định là `%LOCALAPPDATA%\Programs\ExtraIconFolder`, thường nằm trên ổ C. Bộ cài tạo lối tắt trong Start và đăng ký menu cho tài khoản Windows hiện tại.

- **Thư viện** có 24 icon vẽ sẵn với sáu icon mỗi hàng. Chọn thư mục đích, bộ icon hoặc thư mục con, tìm theo tên rồi bấm icon để xem trước. Ô tìm kiếm nhận từ khóa tiếng Việt có dấu và không dấu.
- **Tùy biến** tạo icon từ màu thư mục, ảnh bìa PNG hoặc JPEG và nhãn dán. Bấm **Áp dụng icon** để đổi icon thư mục, hoặc **Lưu mẫu** để dùng lại trong bộ **Mẫu đã lưu**.
- **Cài đặt** có chủ đề **Sáng**, **Tối** và **Hệ thống**, cùng bốn màu nhấn **Xanh ngọc**, **Xanh lam**, **Tím** và **Hổ phách**. Thay đổi áp dụng ngay và được lưu. Mặc định ứng dụng theo chủ đề Windows và dùng màu tím.
- Trong **Cài đặt**, có thể chọn thư mục icon cá nhân, quét lại thư viện và quản lý menu chuột phải. Thư viện cá nhân hỗ trợ `.ico`, `.png`, `.jpg` và `.jpeg`.

Menu **Thay đổi Icon Thư mục** có ba lệnh mở ứng dụng, khôi phục icon gốc và làm mới icon. Kiểu cũ nằm trong **Hiển thị thêm tùy chọn** trên Windows 11.

### Bật menu chính của Windows 11

ExtraIcon dùng `IExplorerCommand` trong một gói MSIX riêng cho menu. Lối tắt trong Start mở ứng dụng Win32 trực tiếp. Nếu Windows hiện thông báo **Repair** ở bản 0.4.1 trở về trước, chạy bộ cài mới để thay lối tắt và gỡ đăng ký gói menu cũ. Nếu menu chính chưa bật lại được, bộ cài sẽ thử bật menu chuột phải kiểu cũ.

1. Cài ExtraIcon từ bộ cài trong repo này. Vào **Cài đặt → Menu chính của Windows 11 → Chứng chỉ…**.
2. Kiểm tra chứng chỉ **CN=ExtraIconFolder** có SHA-256 `d825f9c29390e8f4f131d790ee985817d40e61ce889ef56fe2084a98e6dda900`. Chứng chỉ mới có hạn đến ngày **04/12/2076** và cần được tin cậy một lần, kể cả khi bạn đã thêm chứng chỉ của bản cũ. Chọn **Cài đặt chứng chỉ → Máy tính cục bộ → Trusted People**. Windows yêu cầu quyền quản trị để thêm vào kho này. [Chứng chỉ công khai](./dist/ExtraIconFolder.Menu.cer)
3. Trở lại ExtraIcon và bấm **Bật menu chính**. Nếu gói đã đăng ký và Windows báo cần sửa, dùng **Sửa menu chính** để cài lại gói. Nếu Explorer chưa cập nhật menu, khởi động lại Windows Explorer từ Trình quản lý tác vụ hoặc đăng xuất rồi đăng nhập.

Lỗi đăng ký gói được ghi trong `%LOCALAPPDATA%\ExtraIconFolder\menu-error.log`. Nếu lối tắt đã ghim trước đây vẫn báo **Repair**, mở ExtraIcon từ mục mới trong Start và ghim lại. [Tài liệu Microsoft về menu chính của Explorer](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/integrate-packaged-app-with-file-explorer)

### Khôi phục và làm mới

- **Khôi phục icon gốc** trả lại icon đã lưu trước khi ExtraIcon thay đổi thư mục.
- **Trả về mặc định** bỏ thiết lập icon riêng để dùng icon thư mục Windows. Có thể dùng **Khôi phục icon gốc** để lấy lại thiết lập đã lưu.
- **Làm mới icon** đặt lại thuộc tính Hidden và System cho các tệp ExtraIcon quản lý, rồi yêu cầu Explorer cập nhật thư mục đã chọn và thư mục cha.

Khi áp dụng, ExtraIcon lưu `desktop.ini`, icon và bản khôi phục dưới dạng tệp hệ thống ẩn. Mở thư mục trong ExtraIcon hoặc bấm **Làm mới icon** để ẩn lại tệp do bản cũ quản lý. Các mục cấu hình khác trong `desktop.ini` được giữ lại. Explorer vẫn có thể hiển thị các tệp này nếu bạn bật hiển thị cả tệp ẩn lẫn tệp hệ thống được bảo vệ.

Cấu hình thư viện lưu tại `%LOCALAPPDATA%\ExtraIconFolder\settings.json` và mẫu tự tạo tại `%LOCALAPPDATA%\ExtraIconFolder\Custom Icons`. Gỡ ứng dụng qua **Cài đặt Windows → Ứng dụng đã cài đặt**. Bộ gỡ xóa chương trình, lối tắt và đăng ký cả hai menu. Windows quản lý chứng chỉ đã nhập thủ công trong **Trusted People**. Icon đã áp dụng nằm trong từng thư mục.

## Build

Cần Rust stable, MinGW-w64 x64 và NSIS 3.11 trở lên có đích `amd64-unicode`.

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --locked --workspace --release --target x86_64-pc-windows-gnu
makensis installer/ExtraIconFolder.nsi
```

Bộ cài nằm ở `dist/ExtraIcon.exe` và chứa MSIX đã ký cùng chứng chỉ công khai trong `dist`. Chạy `cargo test --locked --workspace --release` trên Windows để kiểm tra menu COM, ghép icon và cập nhật, ẩn, khôi phục `desktop.ini`.

Để đóng gói bản MSIX mới, sao chép `installer/modern` vào thư mục tạm. Thêm `ExtraIconFolderMenuHost.exe` và sao chép `extra_icon_folder_menu.dll` với tên `ExtraIconFolderMenu.dll` vào cùng thư mục với `AppxManifest.xml`. Chạy `MakeAppx pack` với thư mục tạm, rồi ký bằng `SignTool sign /fd SHA256` và chứng chỉ ký mã có chủ thể khớp `Identity/@Publisher`. Đặt MSIX đã ký và tệp CER công khai vào `dist` trước khi chạy NSIS. Khóa ký riêng được giữ ngoài repo.

## Tham khảo

Vùng xem trước, thư viện tìm kiếm và cách kết hợp màu, ảnh bìa, nhãn dán tham khảo [trình tùy chỉnh thư mục của FolderIco](https://www.folderico.com/folder-icon-editor). Menu Explorer tham khảo [RightClick-Folder-Icon-Tools](https://github.com/ramdany7/RightClick-Folder-Icon-Tools/tree/32f228cd4a6f0e67602798cf0d39e840a6940b22) và lưới icon tham khảo [Folder Explorer](https://github.com/Cafunw/folder-explorer/tree/fc93e79bdfdb838e99dcea9d201e23b7331836f7). ExtraIcon có giao diện Win32 và bộ icon riêng.

Giao diện dùng kiểu chữ **Inter**, bảng màu trung tính và điểm nhấn tím dựa trên giao diện Studio của DriveCraft. Các nút có phản hồi khi rê chuột. Biểu tượng thư mục và cọ vẽ được biên tập từ ảnh người dùng cung cấp. [DriveCraft](https://github.com/fballiano/drivecraft/blob/bede5b6ab1276d35c05ac7c15d3599c4f32c7c83/crates/app/src/theme.rs) · [Giấy phép Inter](./assets/OFL-Inter.txt)
