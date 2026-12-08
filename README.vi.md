# TranferIt cho iPhone

TranferIt kết nối trực tiếp với máy chủ TranferIt Windows bằng WebDAV. Cần **Windows v0.10.6** để dùng thư mục Sync phân loại và thao tác theo quyền.

## Kết nối, chứng chỉ và tài khoản

- Sao chép URL IP trong tab **Kết nối** trên Windows rồi nhập URL, tên đăng nhập và mật khẩu trong app.
- Với HTTPS nội bộ, bấm **Cài đặt cert** để tải CA trực tiếp từ host. Đối chiếu SHA-256 trong popup với mã đang hiển thị trên máy Windows, rồi bấm **Mã khớp · Cài vào TranferIt**. App lưu CA cho đúng máy chủ và xác minh tên/IP khi đăng nhập. Cách này chỉ cài CA trong app.
- Trong **Cài đặt**, có thể thêm, chuyển và xóa máy chủ đã lưu. Vuốt dòng máy chủ để xóa. Tài khoản và mật khẩu được lưu trong Keychain. Có thể khóa màn hình app bằng Touch ID hoặc Face ID, với mã khóa thiết bị làm phương án dự phòng.
- App dùng **Bộ nhớ đệm** để lưu các bản xem và bản tải tạm. Xóa cache giữ nguyên thư mục đồng bộ trong Tệp.

## Đồng bộ và Camera Upload

- Khi chia sẻ một thư mục loại **Sync**, Windows tự tạo hai thư mục con **Document** và **Media**. Chọn thư mục Sync trên iPhone rồi bật từng nhóm, chọn chiều đồng bộ và bấm **Đồng bộ ngay**. Dữ liệu cũ nằm trực tiếp ở gốc thư mục Sync vẫn giữ nguyên.
- Có thể tính dung lượng từng nhóm trên iPhone và máy chủ. Các tệp đồng bộ trên iPhone nằm trong **Tệp → Trên iPhone → TranferIt**.
- Đồng bộ giữ bản còn lại khi người dùng xóa một phía. Nếu hai phía sửa khác nhau, app báo xung đột và giữ cả hai bản.
- **Camera Upload** có các tùy chọn tự động tải ảnh, tải video, chỉ dùng Wi-Fi và chạy nền. Ảnh và video được lưu vào **Media/Camera Uploads**. iOS cấp thời gian chạy nền theo điều kiện thiết bị. Khi chọn chỉ dùng Wi-Fi, tài sản chỉ có trên iCloud chờ được tải về thiết bị.

## Tệp chia sẻ

- Xem tệp trong app bằng Quick Look hoặc chọn **Tải xuống / Mở bằng…** để lưu vào Tệp hay dùng ứng dụng khác.
- Thư mục được máy chủ báo có quyền ghi cho phép tải lên, xóa và di chuyển trong cùng thư mục chia sẻ. Di chuyển không ghi đè tệp đích. Chia sẻ qua Cloudflare giữ quyền chỉ đọc.

## Tải và build

[Tải TranferIt-unsigned.ipa](dist/TranferIt-unsigned.ipa) cho iOS 16 trở lên. IPA cần ký trước khi cài.

Chạy `ci/build-unsigned-ipa.sh` trên macOS có Xcode. Tệp kết quả nằm ở `build/TranferIt-unsigned.ipa`.
