# TranferIt cho iPhone

Ứng dụng iOS kết nối trực tiếp với TranferIt bằng WebDAV. Màn hình đăng nhập chỉ dành cho TranferIt. Sau khi kết nối thành công, URL và tài khoản được lưu trong Keychain trên iPhone.

## Sử dụng

- Dùng **Sao chép IP** trong tab **Kết nối** của TranferIt Windows và nhập URL gồm giao thức và cổng.
- Với HTTPS nội bộ, iPhone có thể xác minh qua kho tin cậy hệ thống. Nếu cần, mở **Chứng chỉ HTTPS nội bộ** trên màn hình đăng nhập. Tải tệp CA qua tab **Kết nối** trên Windows, nhập mã SHA-256 hiển thị trực tiếp trên máy Windows và chọn tệp `TranferIt-Local-CA.cer`. App chỉ lưu CA khi mã khớp và vẫn kiểm tra tên/IP trong chứng chỉ.
- Trên Windows, chia sẻ một thư mục loại **Sync**. Trên iPhone vào **Đồng bộ**, chọn thư mục và chọn đồng bộ hai chiều, gửi, hoặc nhận. Lần đầu chạy sẽ tạo thư mục trong **Tệp → Trên iPhone → TranferIt**.
- Bật **Tự động đồng bộ** để đồng bộ khi mở app và định kỳ 5 phút khi app đang mở. iOS quyết định thời điểm chạy nền. Đồng bộ không truyền thao tác xóa. Tệp cùng tên có thay đổi ở cả hai bên được giữ nguyên và báo xung đột.

## Tải và build

[Tải TranferIt-unsigned.ipa](dist/TranferIt-unsigned.ipa) cho iOS 16 trở lên. IPA cần ký trước khi cài. Bản này dùng bundle ID riêng `app.tranferit.ios`. Đăng nhập một lần sau khi cài để lưu tài khoản mới.

Chạy `ci/build-unsigned-ipa.sh` trên macOS có Xcode. Tệp kết quả nằm ở `build/TranferIt-unsigned.ipa`.

Lịch sử nhánh lưu mã nguồn Seafile iOS mà các bản trước sử dụng. Bản hiện tại giữ biểu tượng TranferIt và dùng dự án iOS riêng.
