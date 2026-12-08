# TranferIt cho iPhone

Bản iOS được phát triển từ [haiwen/seafile-iOS](https://github.com/haiwen/seafile-iOS/tree/fa8b6118b9d219f49a6523f61f2be1f0e24dc18a) theo giấy phép Apache 2.0.

Trong **Add Server**, chọn **TranferIt** và nhập đầy đủ địa chỉ Windows gồm giao thức và cổng, ví dụ `http://192.168.1.10:8080`. Dùng tên đăng nhập và mật khẩu trong tab **Kết nối** của TranferIt. Nếu dùng địa chỉ HTTPS nội bộ, iPhone cần tin cậy CA của TranferIt. App nhớ địa chỉ và tên đăng nhập sau khi kết nối thành công. Mật khẩu chỉ được giữ trong phiên.

App duyệt thư mục bằng WebDAV, mở bảng chia sẻ iOS để lưu tệp tải về và cho phép tải tệp lên từ nút **+** trong thư mục có quyền ghi. Để dùng một máy chủ Seafile, chọn **Seafile** trong cùng biểu mẫu.

## Tải và build IPA

[Tải TranferIt-unsigned.ipa](dist/TranferIt-unsigned.ipa) từ nhánh `seafile-ios`. Thiết bị cần iOS 16 trở lên và IPA cần được ký trước khi cài. Khi ký lại các phần mở rộng Seafile, thông tin định danh và quyền App Groups phải phù hợp với hồ sơ ký.

Trên macOS có Xcode, iOS SDK và CocoaPods, chạy:

```sh
ci/build-unsigned-ipa.sh
```

Kết quả nằm tại `build/TranferIt-unsigned.ipa`.
