# TranferIt cho iPhone

TranferIt kết nối với máy chủ TranferIt Windows bằng WebDAV. Dùng **Windows v0.10.7** để nhận tệp qua Bonjour, tải chứng chỉ qua cổng dự phòng và đồng bộ qua Cloudflare.

## Máy chủ và chứng chỉ

- Nhập URL máy chủ, tên đăng nhập và mật khẩu. Tài khoản được lưu trong Keychain.
- Với HTTPS LAN, bấm **Cài đặt cert**. App thử tải CA từ host, sau đó thử cổng HTTP kế bên của máy chủ. Nếu cổng tự động bận, nhập cổng hiện ở dòng **Trang cài chứng chỉ** trong TranferIt Windows. Đối chiếu SHA‑256 hiển thị trên hai thiết bị rồi xác nhận.
- Trong **Cài đặt**, có thể đổi máy chủ, xóa tài khoản, khóa app bằng sinh trắc học, chọn giao diện Sáng/Tối/Hệ thống và dọn cache.

## Đồng bộ

- Trên Windows, chia sẻ thư mục loại **Sync**. Máy chủ tạo **Document**. Camera Upload tạo **Camera Upload** cùng cấp khi sử dụng.
- Trên iPhone, vào **Đồng bộ**, chọn thư mục Sync và chiều đồng bộ. Lần đồng bộ Document đầu tiên gắn thư mục **Tệp → Trên iPhone → TranferIt → TranferIt** với cặp tài khoản và thư mục đó. Sao chép tệp vào đó để gửi sang **Document** khi tự động đồng bộ được bật. Các máy chủ và thư mục khác có vùng lưu riêng.
- Khi cần dùng dữ liệu di động, bật **Cho phép đồng bộ Sync qua Cloudflare** trong TranferIt Windows. Trên iPhone, bật **Dùng Cloudflare cho máy chủ này** trong tab **Đồng bộ**, rồi nhập URL HTTPS tunnel. Dùng cùng tên thư mục Sync để tiếp tục đồng bộ với thư mục local hiện tại. Kích thước upload phụ thuộc giới hạn của Cloudflare.
- Tab hiển thị số tệp đã xử lý, cho dừng tác vụ và tiếp tục chỉnh tùy chọn trong lúc đồng bộ. Với Camera Upload, iOS quyết định lịch chạy nền và tùy chọn chỉ dùng Wi-Fi vẫn được áp dụng.

## Duyệt và truyền tệp

- Tìm theo tên trong thư mục đang mở. Cuối danh sách hiển thị số tệp, thư mục và dung lượng. **Xem** và **Tải xuống** hiển thị tiến độ và nút hủy. Các thao tác vuốt khả dụng theo quyền chia sẻ.
- Trong **Truyền tệp → Gửi**, quét QR nhận của TranferIt trên PC rồi chọn tệp. Nếu QR dùng HTTPS LAN, cài CA cho địa chỉ IP đó trong app trước.
- Trong **Truyền tệp → Nhận**, để tab mở và giữ iPhone cùng Wi-Fi. Trên PC, chọn **Gửi → LocalSend → TranferIt iPhone**. Sau khi bạn xác nhận trên iPhone, tệp đến được lưu trong **Tệp → Trên iPhone → TranferIt → Download**.

## Tải và build

[Tải TranferIt-unsigned.ipa](dist/TranferIt-unsigned.ipa) cho iOS 16 trở lên. IPA cần ký trước khi cài.

Chạy `ci/build-unsigned-ipa.sh` trên macOS có Xcode.
