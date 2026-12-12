# TranferIt

TranferIt là ứng dụng desktop chia sẻ thư mục và truyền tệp qua mã QR. Tải ứng dụng và mở trực tiếp. [Tranferit-x64.exe cho Windows x64](Tranferit-x64.exe)

Giao diện desktop lấy cảm hứng từ [DriveCraft](https://github.com/fballiano/drivecraft).

## Dùng chương trình

1. Trong **Thư mục chia sẻ**, thêm thư mục và chọn **Tên URL**, **Kiểu** và quyền **Chỉ đọc**.
2. Trong **Kết nối**, nhập tên đăng nhập, mật khẩu và cổng rồi bấm **Khởi động**. Cổng mặc định là `5005`.
3. Bấm **Mở** để mở địa chỉ máy chủ đang hiển thị bằng trình duyệt mặc định. **Sao chép URL** và **Sao chép IP** hiện phản hồi khi địa chỉ đã vào clipboard. Ví dụ với cổng `8080`, các thư mục tên `music`, `video` và `ebooks` xuất hiện tại `http://IP:8080/music/`, `http://IP:8080/video/` và `http://IP:8080/ebooks/`.

Cửa sổ mở với chiều cao 640 px ở tỷ lệ hiển thị 100% và có thể thu gọn thêm theo vùng làm việc của Windows. Bên trái nút **Refresh**, **↑** là tốc độ máy chủ gửi và **↓** là tốc độ máy chủ nhận. Đồng hồ cập nhật khoảng một giây một lần và chọn đơn vị B/s, KB/s, MB/s hoặc GB/s theo lưu lượng của TranferIt.

Trong **Thư mục chia sẻ**, bấm **Ngừng chia sẻ** để tạm ẩn một thư mục khỏi máy chủ và giữ mục đó trong danh sách. Bấm **Chia sẻ lại** để mở lại địa chỉ cũ. Thay đổi có hiệu lực ngay khi máy chủ đang chạy và được lưu cho lần mở sau. Máy chủ bỏ qua thư mục bị lỗi khi khởi động và ghi lý do vào **Nhật ký**. Mục bị lỗi chỉ có nút **Bỏ chia sẻ**. TranferIt hỏi xác nhận trước khi gỡ mục khỏi danh sách và giữ nguyên tệp trên máy.

### Truyền tệp giữa máy tính và điện thoại

Trong **Kết nối**, bật **Cho phép truy cập từ mạng LAN** và khởi động máy chủ. Mở **Truyền tệp**, chọn **Gửi** hoặc **Nhận** trên máy tính, rồi quét mã bằng điện thoại cùng mạng Wi-Fi. Mã QR LAN dùng địa chỉ IPv4 cả khi bật HTTPS. Sau khi kết nối, bạn có thể chuyển loại ngay ở một trong hai thiết bị và cả hai giao diện sẽ cập nhật.

- **Tệp** cho phép gửi một hoặc nhiều tệp. Chọn thư mục lưu trên máy tính trước khi nhận. Mỗi tệp gửi từ điện thoại tối đa 2 GB. Nhấp vào thông báo Windows để mở thư mục lưu.
- **Thư mục** đóng gói thư mục gửi từ máy tính thành ZIP để tải trên điện thoại. Khi điện thoại hỗ trợ chọn thư mục, TranferIt lưu lại cây thư mục của các tệp đã gửi. Với trình duyệt thiếu trình chọn thư mục, có thể gửi ZIP qua mục **Tệp**.
- **Ghi chú** đồng bộ khi gõ, tối đa 256 KB. Nút **Gửi bảng nhớ tạm** nằm dưới ô nhập. Nếu trình duyệt cần thao tác thủ công, bấm nút rồi dùng lệnh **Dán** trên điện thoại, hoặc bấm **Sao chép vào bảng nhớ tạm** khi nhận.

TranferIt xuất hiện trong LocalSend khi mở tab **Truyền tệp**. Để nhận, chọn thư mục lưu và xác nhận yêu cầu trên máy tính. Khi bấm **Gửi**, ứng dụng hiển thị mã QR theo mặc định. Bấm **LocalSend** để mở cửa sổ chọn thiết bị, **Quét lại** hoặc **Nhập IP**. Chọn thiết bị để chuyển sang gửi qua LocalSend, hoặc chọn **Dùng mã QR** để quay lại. Bấm vùng gửi để mở hộp chọn hoặc kéo thả tệp hay thư mục vào đó. Thư mục gửi qua LocalSend được đóng gói thành ZIP. LocalSend sử dụng multicast UDP cổng 53317 trên các bộ điều hợp mạng đang hoạt động. Nếu Wi-Fi chặn multicast, dùng IP và cổng của thiết bị để tìm trực tiếp. Địa chỉ của TranferIt hiện trong chế độ nhận LocalSend. Nếu Windows hỏi quyền mạng, chọn mạng riêng.

Đánh dấu **Nhớ thiết bị** rồi bấm **Chấp nhận** để tự nhận tệp từ thiết bị đó trong các lần sau. TranferIt nhận diện thiết bị qua chứng chỉ TLS của LocalSend. Nếu thiết bị chưa xác minh được chứng chỉ hoặc đổi chứng chỉ, bạn xác nhận lần gửi theo cách thủ công. Khi đã có thiết bị được nhớ và thư mục lưu còn dùng được, LocalSend sẵn sàng ngay khi mở TranferIt. Vào **Cài đặt → Thiết bị LocalSend đã nhớ** để quên thiết bị.

Nếu LocalSend báo lỗi UDP sau khi đổi mạng, TranferIt thử thiết lập lại socket và quét lại. Nếu đến bước gửi mới báo hết thời gian chờ TCP, mở LocalSend trên thiết bị nhận và kiểm tra hai thiết bị cùng Wi-Fi. **Nhập IP** giúp khi Wi-Fi chặn multicast, với điều kiện hai thiết bị vẫn truy cập được TCP cổng `53317` của nhau. Truyền tệp lớn dùng thời hạn theo thời gian ngừng truyền dữ liệu; các gói tiến triển đều có thể tiếp tục lâu hơn 45 giây.

Mã QR của mỗi hướng có hiệu lực 10 phút. Tạo mã mới chỉ thay mã của hướng đang dùng. Dừng hoặc khởi động lại máy chủ sẽ hủy cả hai mã.

Số phiên bản nằm dưới logo. Tab **Thông tin** hiển thị các thay đổi mới nhất, tên tác giả BS. Nguyễn Văn Phê và số điện thoại 058258099.

Trang gốc của máy chủ hiển thị các thư mục chia sẻ theo **Lưới** hoặc **Bảng**. Bấm tên thư mục để truy cập Media hoặc thư viện Document.

### Màn hình phụ trên Windows

Mở **Màn hình phụ**, chọn **Mạng LAN** hoặc **Internet**, rồi chọn một **Màn hình** hoặc **Chương trình** đang mở. Chọn **Chia sẻ cả âm thanh** trước khi bấm **Bắt đầu chia sẻ** nếu muốn truyền tiếng từ thiết bị phát mặc định của Windows. Trên điện thoại, quét mã QR bằng trình duyệt và bấm **Bật âm thanh** để nghe. Với LAN, máy chủ phải đang chạy và cho phép truy cập LAN. Với Internet, chờ Cloudflare Tunnel cấp địa chỉ trước khi bắt đầu.

Mã QR mở phiên xem mới trong 10 phút. **Tạo mã mới** đổi liên kết mà phiên đang xem vẫn tiếp tục. **Dừng chia sẻ** đóng phiên cho tất cả thiết bị. Mỗi phiên hỗ trợ tối đa bốn thiết bị xem cùng lúc. Trong trình duyệt có thể xoay hình 90°, chọn **Vừa khung**, **Phủ kín** hoặc **Kéo giãn** và bật **Toàn màn hình**. Hình tự xoay khi tỉ lệ ngang/dọc của nguồn và khung xem khác nhau. Có thể dùng nút **Xoay** trước khi vào toàn màn hình để đặt chiều theo ý mình. Chế độ toàn màn hình của trang có nút bánh răng để đổi cách hiển thị, chỉnh âm thanh và thoát. Nếu Safari chỉ hỗ trợ toàn màn hình qua video, trình phát gốc của thiết bị quản lý các nút. Khi chia sẻ một chương trình, giữ cửa sổ mở. Một số chương trình tăng tốc GPU có thể yêu cầu chia sẻ cả màn hình thay vì cửa sổ.

Khi trang xem màn hình hoặc truyền tệp qua QR mất kết nối, trang đếm ngược 10 giây và hủy đếm nếu kết nối trở lại. Khi hết giờ, ứng dụng kết thúc phiên trên thiết bị xem và thử đóng thẻ. Trình duyệt chặn tự đóng sẽ hiển thị thông báo đóng thẻ thủ công.

Để kéo thả cửa sổ sang điện thoại, Windows cần nhận diện một màn hình thứ hai. Gắn đầu giả lập HDMI hoặc cài **Virtual Display Driver** có chữ ký, mở **Cài đặt màn hình Windows** và chọn **Mở rộng**. Bấm **Quét lại** trong TranferIt, chọn màn hình thứ hai và bắt đầu chia sẻ. [Cài driver màn hình ảo](https://github.com/VirtualDrivers/Virtual-Display-Driver#quick-start) · [Deskreen](https://github.com/pavlobu/deskreen)

### Kiểu chia sẻ

- **Media** giữ cách truy cập WebDAV thông thường, ví dụ để ứng dụng nhạc hoặc video mở dữ liệu. Thư mục đã lưu từ phiên bản trước mặc định thuộc kiểu này.
- **Document** mở thư viện trong trình duyệt, với chế độ **Lưới** kiểu kệ sách hoặc **Bảng**, đường dẫn điều hướng và thư mục con. Thư viện ẩn các mục có tên bắt đầu bằng dấu chấm hoặc được Windows đánh dấu Hidden. PDF có thể mở trong trình xem của trình duyệt. Các định dạng như DOCX tải về để mở bằng ứng dụng phù hợp. Ứng dụng khách WebDAV vẫn có thể dùng cùng đường dẫn và tuân theo quyền **Chỉ đọc** của thư mục.
- **Sync** bật đọc và ghi để đồng bộ với TranferIt trên iPhone qua mạng LAN. TranferIt tự tạo **Document** bên trong thư mục chia sẻ. Chọn thư mục và chiều đồng bộ trong tab **Đồng bộ** trên iPhone. Camera Upload tự tạo **Camera Upload** cùng cấp với **Document**. Máy chủ chỉ thay tệp sau khi nhận đủ dữ liệu và kiểm tra tệp hiện tại. [Tải TranferIt cho iPhone](https://github.com/drphe/miniWebDav/blob/seafile-ios/dist/TranferIt-unsigned.ipa)

TranferIt tự lập chỉ mục nền khi thêm thư mục Document lần đầu. Tab **Thư mục chia sẻ** hiển thị tiến độ và cho phép tạm dừng, tiếp tục hoặc cập nhật chỉ mục. Chỉ mục được lưu trong thư mục dữ liệu của ứng dụng và giữ thông tin tên, kích thước, ngày tạo và ngày sửa. Sau khi thay đổi tệp, bấm **Cập nhật index** để tìm theo danh sách mới. Trong lúc cập nhật, tìm kiếm dùng bản chỉ mục đã hoàn thành gần nhất.

Dùng **Tìm trong thư mục này** để tìm theo tên tệp và thư mục con ở vị trí đang mở. Kết quả cập nhật khi gõ và hỗ trợ tiếng Việt có dấu hoặc không dấu. Trên màn hình lớn, panel bên phải hiển thị ô tìm kiếm, số tệp và thư mục ngay bên trong cùng ngày tạo và ngày sửa. Chọn một tệp để xem chi tiết và tải xuống, hoặc mở PDF trong trình duyệt. Các biểu tượng **Sáng**, **Tối** và **Hệ thống** ở góc phải lưu lựa chọn trên trình duyệt.

### Khởi động lại máy chủ

Bấm **Refresh** khi máy chủ đang chạy. TranferIt dừng phiên hiện tại rồi mở lại máy chủ bằng cấu hình hiện tại. Sau khi khởi động lại, tạo mã QR mới nếu cần tiếp tục truyền tệp.

### Cài đặt

- **Ngôn ngữ** chuyển giao diện desktop và menu khay giữa **Tiếng Việt** và **English**. Tiếng Việt là mặc định.
- **Giao diện** chuyển giữa **Sáng**, **Tối** và **Hệ thống**. Lựa chọn được lưu cho lần mở sau.
- **Tự khởi động máy chủ khi mở TranferIt** tự bật máy chủ với cấu hình đã lưu.
- **Khởi động cùng Windows** mở ứng dụng trong khay khi đăng nhập. Bật thêm tùy chọn khởi chạy server nếu muốn máy chủ tự phục vụ ngay.
- **Chống máy tính ngủ** giữ máy thức trong thời gian máy chủ đang chạy. Tùy chọn này áp dụng trên Windows.

### Truy cập LAN và khay hệ thống

Bật **Cho phép truy cập từ mạng LAN** để thiết bị khác kết nối. Tab **Kết nối** ưu tiên hiển thị URL IPv4. Tên mặc định là `bs-phe.local`. Dừng máy chủ để đổi **Tên máy chủ trong LAN**, rồi bấm **Áp dụng tên**. Nếu mDNS lỗi khi đăng ký, TranferIt ghi vào **Nhật ký** và tiếp tục phục vụ qua IP. Nếu `.local` không đến được nhưng IP hoạt động, hãy kiểm tra mạng gia đình được đặt là **Riêng tư** và tường lửa cho phép UDP 5353 trên mạng đó. Truy cập bằng IP cần TCP trên cổng máy chủ.

HTTP là mặc định. **Mã hóa dữ liệu** bật HTTPS bằng CA nội bộ của TranferIt. CA có thời hạn khoảng 50 năm. Khi khởi động máy chủ, TranferIt cấp chứng chỉ HTTPS mới cho tên và các địa chỉ IPv4 LAN đang hoạt động từ cùng CA. Nếu IP mới xuất hiện sau khi khởi động, **Làm mới máy chủ** để cấp lại chứng chỉ trước khi tạo mã QR dùng IP đó. Khóa CA trên Windows được bảo vệ bằng DPAPI của tài khoản hiện tại.

- Trên máy Windows chạy TranferIt, vào **Kết nối → Tin cậy HTTPS trên máy này** rồi mở lại trình duyệt.
- Trong app TranferIt trên iPhone, nhập URL HTTPS và bấm **Cài đặt cert**. Đối chiếu SHA-256 trong popup với mã ở tab **Kết nối** của Windows, rồi cài vào app. App có thể thử tải CA qua cổng kế tiếp của máy chủ hoặc dùng cổng hiện ở dòng **Trang cài chứng chỉ**. Với Safari hoặc thiết bị khác, mở **Trang cài chứng chỉ cho thiết bị LAN** và làm theo hướng dẫn trên trang để cài vào kho tin cậy của thiết bị.

### Chia sẻ qua Cloudflare Tunnel

Đăng nhập TranferIt trên iPhone bằng URL HTTPS của tunnel để đồng bộ các thư mục **Sync**. Sau khi xác thực, ứng dụng có thể tạo thư mục và tải tệp lên trong vùng **Document** và **Camera Upload**.


Trong **Kết nối**, mở **Cấu hình Cloudflare** và chọn chế độ.

- **Liên kết tạm** tạo URL `trycloudflare.com` mới mỗi lần bật **Bật chia sẻ từ xa**. Chế độ này phù hợp để thử qua 4G/5G. [Quick Tunnels](https://developers.cloudflare.com/tunnel/get-started/quick-tunnels/)
- **Tên miền cố định** cần tài khoản Cloudflare và tên miền đã kết nối với Cloudflare. Tạo một tunnel quản lý trên Cloudflare Zero Trust. Trong tuyến **Published application**, chọn hostname chia sẻ, loại **HTTP** và địa chỉ dịch vụ `127.0.0.1:53318`. Nhập hostname và token của tunnel vào TranferIt, bấm **Lưu**, rồi bật **Bật chia sẻ từ xa**. Trên Windows, token được mã hóa bằng DPAPI của người dùng hiện tại. [Tạo Cloudflare Tunnel](https://developers.cloudflare.com/tunnel/setup/)

**Số thiết bị tối đa cùng kết nối** nhận giá trị từ 1 đến 100 và mặc định là 10. TranferIt tính theo IP công khai đang tải hoặc xem. Các thiết bị chung IP dùng chung một suất. Thay đổi có hiệu lực khi bấm **Lưu**, kể cả khi tunnel đang chạy. Ứng dụng giới hạn số yêu cầu đồng thời và tốc độ gửi yêu cầu theo từng IP và toàn tunnel. Yêu cầu vượt giới hạn nhận mã `429` để thử lại sau.

TranferIt hiển thị URL công khai cùng giao thức và điểm kết nối của connector nếu Cloudflare cung cấp. Người nhận mở URL trong trình duyệt và đăng nhập bằng tên người dùng, mật khẩu chia sẻ để xem hoặc tải tệp. Link công khai cấp quyền đọc, và phản hồi yêu cầu bộ nhớ đệm bỏ qua dữ liệu riêng tư bằng `private, no-store`. Tắt chia sẻ hoặc dừng máy chủ để đóng tunnel.

Connector mặc định dùng IPv4 và chế độ **Tự động (QUIC/HTTP/2)**. Chế độ này ưu tiên QUIC và có thể chuyển sang HTTP/2 nếu UDP bị chặn. Trong **Cấu hình Cloudflare**, chọn **HTTP/2 (TCP)** nếu các lần thử QUIC thường bị timeout. Bỏ chọn **Chỉ dùng IPv4 để kết nối Cloudflare** nếu mạng cần IPv6. Sau khi lưu, tắt rồi bật lại chia sẻ từ xa để áp dụng cấu hình kết nối. TranferIt yêu cầu proxy giữ nguyên dữ liệu của các tệp hỗ trợ đọc từng đoạn và ghi cảnh báo có mã `429` khi giới hạn từ chối yêu cầu. Tốc độ qua 4G/5G phụ thuộc đường tải lên của máy chủ và tuyến của các nhà mạng. [Tham số Cloudflare Tunnel](https://developers.cloudflare.com/tunnel/advanced/run-parameters/) · [Mạng Cloudflare](https://www.cloudflare.com/network/)

Bản Windows có connector nhúng kiểm tra SHA-256 và dùng lại tệp `%LOCALAPPDATA%\Tranferit\cloudflare\cloudflared.exe` khi bật chia sẻ từ xa. Windows Firewall có thể hỏi ở lần đầu gặp đường dẫn này. Cloudflare Tunnel sử dụng kết nối đi ra từ máy chủ. [Cấu hình tường lửa cho Cloudflare Tunnel](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnels/tunnel-with-firewall/)

Khi connector báo hết địa chỉ Cloudflare khả dụng, **Thử lại bằng HTTP/2 · IP tự động** khởi chạy lại tunnel với HTTP/2 và địa chỉ IPv4/IPv6 tự động trong phiên đó. Để thay đổi lựa chọn cho các phiên sau, dùng **Cấu hình Cloudflare**.

Trên Windows, bấm **×** để ẩn cửa sổ và tiếp tục phục vụ. Giữ **Ctrl** rồi bấm **×** trên cửa sổ chính để dừng máy chủ và thoát hẳn TranferIt. Nhấp đúp biểu tượng khay hoặc chọn **Cài đặt…** để mở lại cửa sổ đã ẩn. Menu khay có các lệnh bật, dừng, khởi động lại máy chủ và thoát. Trong tab **Nhật ký**, yêu cầu hiển thị giờ của máy, độ lệch UTC, IP kết nối và thông tin thiết bị khi có. Bạn có thể sao chép nhật ký và sẽ thấy thông báo xác nhận.

Nếu mở EXE trong lúc TranferIt đang chạy, ứng dụng báo phiên hiện tại đang hoạt động. Trên Windows, mở lại cửa sổ từ biểu tượng TranferIt ở khay hệ thống.

TranferIt lưu dữ liệu Windows tại `%LOCALAPPDATA%\Tranferit`. Lần mở đầu tiên sau khi nâng cấp, ứng dụng sao chép cấu hình, token Cloudflare đã mã hóa và các cặp chứng chỉ HTTPS local từ `%LOCALAPPDATA%\MiniWebDAV`. Nếu chưa có `settings-rust.json`, ứng dụng có thể đọc cấu hình Python `config_v3.json`. Nhật ký lưu tối đa 250 mục trong bộ nhớ của phiên hiện tại.

## Build từ mã nguồn

Trên Windows x64 với Rust stable và Visual Studio Build Tools (Desktop development with C++):

```powershell
cargo build --release --locked
```

Tệp build nằm tại `target\release\tranferit.exe`. Trên Linux có MinGW-w64 x64:

```sh
rustup target add x86_64-pc-windows-gnu
cargo build --release --locked --target x86_64-pc-windows-gnu
```

Tệp Windows build chéo nằm tại `target/x86_64-pc-windows-gnu/release/tranferit.exe`.

Để nhúng connector Windows x64, tải `cloudflared-windows-amd64.exe` v2026.12.0 chính thức, kiểm tra mã SHA-256 `d0e5ea55d46d0d28e5b55029f5a960b08751594634eb75e43652aeeb0082bcba`, rồi nén GZIP và truyền đường dẫn khi build. [Bản phát hành cloudflared](https://github.com/cloudflare/cloudflared/releases/tag/2026.12.0)

```sh
gzip -n -9 -c cloudflared-windows-amd64.exe > cloudflared-windows-amd64.exe.gz
TRANFERIT_CLOUDFLARED_GZIP="$PWD/cloudflared-windows-amd64.exe.gz" cargo build --release --locked --target x86_64-pc-windows-gnu
```

Khi phát triển, có thể đặt `cloudflared.exe` cạnh TranferIt hoặc trong PATH. [Giấy phép Apache 2.0 của cloudflared](third-party/cloudflared-LICENSE.txt)

Trên Linux có X11 và OpenGL, dùng `cargo run --locked` để mở giao diện. Có thể chạy trực tiếp máy chủ từ cấu hình JSON bằng `cargo run --locked -- --serve /path/to/config.json`.
