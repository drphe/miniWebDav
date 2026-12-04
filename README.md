# EbookServer Rust

Bản Windows 10/11 x64 chuyển lõi máy chủ EbookServer v5.0.1.1 sang Rust. Giao diện thư viện và trình đọc web sử dụng tài nguyên đi kèm trong `web/`.

## Chạy trên Windows

1. Giải nén toàn bộ `EbookServer-Rust-0.1.0-windows-x64.zip` vào thư mục bạn có quyền ghi.
2. Mở `EbookServer.exe` và nhập thư mục chứa sách ở lần chạy đầu. Ứng dụng lưu cấu hình cạnh EXE trong `ebookserver.json`.
3. Mở `http://127.0.0.1:8780` nếu trình duyệt chưa tự bật. Nhấn **Quản lý thư viện** để quét lại tủ sách. Nhấn **Ctrl+C** trong cửa sổ máy chủ để dừng.

Để chia sẻ qua mạng nội bộ, chạy PowerShell trong thư mục đã giải nén:

```powershell
.\EbookServer.exe --lan
```

Thiết bị khác mở `http://IP-máy-chạy-server:8780`. Bạn cũng có thể lưu `"listen": "0.0.0.0:8780"` trong cấu hình. Khi chưa đặt mật khẩu, máy khác trong LAN có thể duyệt, đọc và tải sách. Thao tác tải lên, sửa và quản lý thư viện được mở trên máy chủ. Đặt `password` trong cấu hình để dùng các thao tác này từ thiết bị đã đăng nhập. Máy chủ dùng HTTP.

Thêm tủ sách vào cấu hình hiện có:

```powershell
.\EbookServer.exe --library 'D:\Tủ sách' --library 'E:\Sách tham khảo'
```

Tủ đầu tiên là nơi nhận tệp tải lên. Có thể đổi tên tủ, thứ tự và đường dẫn trong `ebookserver.json` khi máy chủ đã dừng. Giữ trường `id` nếu di chuyển tủ sang ổ khác.

## Dùng lại dữ liệu cũ

Chọn đúng thư mục gốc của mỗi tủ sách. Lần lập chỉ mục đầu tiên của tủ sẽ đọc `.EbookServerData/ebook_index.db` cũ nếu có, giữ metadata, lượt tải và các trường định danh Telegram. Ảnh bìa cũ trong `.EbookServerData/covers/` được tái sử dụng. Chỉ mục Rust nằm trong `data/catalog.sqlite3`. Nếu bạn chỉ có bản sao lưu `.edb`, khôi phục bằng EbookServer cũ trước khi trỏ bản Rust vào thư mục đã khôi phục.

Sách mới dùng ID theo tủ. Liên kết ID cũ được mở khi ID đó chỉ khớp một sách. Sách xóa từ giao diện được chuyển vào `.EbookServerData/rust-trash/` của tủ.

## Tính năng trong bản này

- Duyệt nhiều tủ, phân trang SQLite, tìm kiếm tiếng Việt không dấu bằng FTS5 và giữ lịch sử đọc trong trình duyệt.
- Đọc PDF, EPUB và Kindle trên web. Tải sách, xem và tải mục bên trong ZIP/CBZ. PDF hỗ trợ yêu cầu HTTP Range.
- Tải lên tối đa 500 MiB mỗi tệp. Dữ liệu đi một lượt qua tệp tạm và chỉ xuất hiện trong tủ sau khi ghi xong.
- Quét thư viện với bảng tạm SQLite. Người đọc tiếp tục dùng chỉ mục hiện có trong khi máy chủ duyệt ổ đĩa. Metadata và ảnh bìa EPUB chạy trong tác vụ nền riêng.
- Chỉnh thông tin, đổi tên tệp, đổi bìa và sao chép thông tin giữa các sách. Metadata chỉnh sửa được lưu trong chỉ mục Rust. Có thể tải lên bìa cho PDF hoặc dùng bìa đã tạo từ bản cũ.
- Mục nghe sách có thể chuyển sang dịch vụ TTS bên ngoài qua `tts_url` trong cấu hình.

Bản này dùng cửa sổ máy chủ và giao diện quản lý web. Tkinter, Telegram bot/đồng bộ, tự chạy TTS và tạo bìa PDF chưa được chuyển. Tài nguyên JavaScript và font giữ các thông báo bản quyền từ gói nguồn.

## Build và kiểm thử

```sh
cargo build --locked --release
cargo build --locked --release --target x86_64-pc-windows-gnu
python tests/smoke.py target/release/ebookserver
```

Khi cross-compile từ Linux, cài target Rust `x86_64-pc-windows-gnu` và dùng linker MinGW-w64 x64. Khi chạy bản build từ source, thêm `--web ./web --library /đường/dẫn/tủ/sách` để máy chủ tìm đúng tài nguyên và tủ sách. Kiểm thử smoke cần Python 3 và curl.
