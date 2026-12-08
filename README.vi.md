# TranferIt cho iPhone

TranferIt kết nối với máy chủ TranferIt Windows bằng WebDAV. Dùng **Windows v0.10.9** để nhận tệp qua Bonjour, duy trì gửi tệp lớn trên mạng chậm và đồng bộ qua Cloudflare.

## Máy chủ và chứng chỉ

- Nhập URL máy chủ, tên đăng nhập và mật khẩu. Tài khoản được lưu trong Keychain.
- Với HTTPS LAN, bấm **Cài đặt cert**. App thử tải CA từ host, sau đó thử cổng HTTP kế bên của máy chủ. Nếu cổng tự động bận, nhập cổng hiện ở dòng **Trang cài chứng chỉ** trong TranferIt Windows. Đối chiếu SHA‑256 hiển thị trên hai thiết bị rồi xác nhận.
- Trong **Cài đặt**, có thể đổi máy chủ, xóa tài khoản, khóa app bằng sinh trắc học, chọn giao diện Sáng/Tối/Hệ thống và dọn cache.

## Đồng bộ

- Trên Windows, chia sẻ thư mục loại **Sync**. Máy chủ tạo **Document**. Camera Upload tạo **Camera Upload** cùng cấp khi sử dụng.
- Trên iPhone, vào **Đồng bộ**, chọn thư mục Sync và chiều đồng bộ. Lần đồng bộ Document đầu tiên gắn thư mục **Tệp → Trên iPhone → TranferIt → Document** với cặp tài khoản và thư mục đó. Sao chép tệp vào đó để gửi sang **Document** khi tự động đồng bộ được bật. Các máy chủ và thư mục khác có vùng lưu riêng.
- Khi cần đồng bộ qua dữ liệu di động, mở tunnel trong TranferIt Windows và đăng nhập trên iPhone bằng chính URL HTTPS của tunnel. Tab **Đồng bộ** dùng máy chủ đang đăng nhập. Kích thước upload phụ thuộc giới hạn của Cloudflare.
- Tab hiển thị số tệp đã xử lý và số tệp đã bỏ qua. App lưu kết quả từng tệp để lượt sau tiếp tục từ những tệp còn lại hoặc có thay đổi. Với Camera Upload, iOS quyết định lịch chạy nền và tùy chọn chỉ dùng Wi-Fi vẫn được áp dụng.

## Duyệt và truyền tệp

- Tìm theo tên trong thư mục đang mở. Cuối danh sách hiển thị số tệp, thư mục và dung lượng. **Xem** và **Tải xuống** hiển thị dung lượng, phần trăm, tốc độ và thời gian còn lại khi máy chủ báo kích thước tệp. Trong lúc tải tệp bạn chọn, app tạm nhường kết nối từ công việc đồng bộ rồi tiếp tục khi tải xong hoặc bị hủy. Các thao tác vuốt khả dụng theo quyền chia sẻ.
- Trong **Truyền tệp → Gửi**, quét QR nhận của TranferIt trên PC, bấm **Chọn tệp**, rồi bấm **Gửi**. Với HTTPS LAN, app có thể dùng lại CA đã lưu. Nếu cần thêm CA, chọn **Cài chứng chỉ cho PC này** sau khi quét và đối chiếu SHA‑256 trong tab **Kết nối** của TranferIt trên Windows.
- Trong **Truyền tệp → Nhận**, để tab mở và giữ iPhone cùng Wi-Fi. Trên PC, chọn **Gửi → LocalSend → TranferIt iPhone**. Sau khi bạn xác nhận trên iPhone, tệp đến được lưu trong **Tệp → Trên iPhone → TranferIt → Download**. Khi truyền dữ liệu, app hiển thị dung lượng, tốc độ và thời gian còn lại.

## Tải và build

[Tải TranferIt-unsigned.ipa](dist/TranferIt-unsigned.ipa) cho iOS 16 trở lên. IPA cần ký trước khi cài.

Chạy `ci/build-unsigned-ipa.sh` trên macOS có Xcode.
