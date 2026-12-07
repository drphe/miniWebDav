# Seafile iOS · Màn hình kết nối đơn giản

Mã nguồn gốc từ [haiwen/seafile-iOS](https://github.com/haiwen/seafile-iOS/tree/fa8b6118b9d219f49a6523f61f2be1f0e24dc18a), phát hành theo Apache 2.0. Bản này mở thẳng biểu mẫu **Add Server** gồm địa chỉ máy chủ, tên đăng nhập và mật khẩu. Địa chỉ chưa có giao thức dùng HTTPS theo mặc định. Nhập đầy đủ `http://` nếu máy chủ Seafile trong mạng nội bộ được cấu hình dùng HTTP.

Địa chỉ là URL gốc của **Seafile Server**, ví dụ `https://seafile.example.com`. Tài khoản sử dụng thông tin đăng nhập trên máy chủ đó. Ứng dụng dùng API và giao thức của Seafile để truy cập thư viện. URL WebDAV của TranferIt dùng giao thức riêng.

## Build IPA chưa ký

Bạn có thể tải [Seafile-Simple-unsigned.ipa](dist/Seafile-Simple-unsigned.ipa) từ nhánh `seafile-ios`.

Trên macOS có Xcode, iOS SDK và CocoaPods, chạy:

```sh
ci/build-unsigned-ipa.sh
```

IPA được lưu tại `build/Seafile-Simple-unsigned.ipa`. Gói dành cho iPhone được tạo từ bản Release arm64 và cần ký trước khi cài. Nếu ký lại các phần mở rộng, thông tin định danh và quyền App Groups phải phù hợp với hồ sơ ký của bạn.
