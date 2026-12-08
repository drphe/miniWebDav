import AVFoundation
import Foundation
import SwiftUI
import UniformTypeIdentifiers

private struct TransferLink {
    let endpoint: URL
    let host: URL

    init(_ code: String) throws {
        guard var parts = URLComponents(string: code),
              let scheme = parts.scheme, ["https", "http"].contains(scheme),
              parts.host != nil, parts.user == nil, parts.password == nil,
              parts.fragment == nil, parts.query == nil, let scanned = parts.url else {
            throw failure("Mã QR không phải liên kết nhận của TranferIt.")
        }
        let path = scanned.path.split(separator: "/")
        guard path.count == 2, path.first == ".transfer", path[1].utf8.count == 32,
              path[1].utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) ||
                  (97...122).contains($0) || $0 == 45 || $0 == 95 }) else {
            throw failure("Hãy quét mã QR ở chế độ Nhận của TranferIt trên PC.")
        }
        parts.path = "/.transfer/" + path[1] + "/"
        guard let endpoint = parts.url else { throw failure("Mã QR không hợp lệ.") }
        parts.path = "/"
        guard let root = parts.url else { throw failure("Địa chỉ PC không hợp lệ.") }
        self.endpoint = endpoint
        host = root
    }

    func push(_ files: [URL], certificate: Data?,
              progress: @escaping @Sendable (Int, Int, Int64, Int64) -> Void) async throws {
        let config = URLSessionConfiguration.ephemeral
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 20
        let peer = Account(url: host, user: "", password: "", certificate: certificate)
        let session = URLSession(configuration: config, delegate: DAVSessionDelegate(peer), delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        struct Status: Decodable { let upload: Bool; let destination: Bool }
        let (data, response) = try await session.data(from: endpoint.appendingPathComponent("state"))
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              let status = try? JSONDecoder().decode(Status.self, from: data), status.upload, status.destination else {
            throw failure("Mã đã hết hạn hoặc PC chưa mở Nhận và chọn thư mục lưu.")
        }
        var kind = URLRequest(url: endpoint.appendingPathComponent("kind"))
        kind.httpMethod = "PUT"
        kind.httpBody = Data("file".utf8)
        let (_, updated) = try await session.data(for: kind)
        guard let kindResponse = updated as? HTTPURLResponse, (200..<300).contains(kindResponse.statusCode) else {
            throw failure("PC chưa sẵn sàng nhận tệp.")
        }
        for (index, file) in files.enumerated() {
            try Task.checkCancellation()
            let accessed = file.startAccessingSecurityScopedResource()
            defer { if accessed { file.stopAccessingSecurityScopedResource() } }
            let metadata = try file.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
            guard metadata.isRegularFile == true, let size = metadata.fileSize else { throw failure("Chỉ có thể gửi tệp.") }
            var request = URLRequest(url: endpoint)
            request.httpMethod = "PUT"
            request.setValue(String(size), forHTTPHeaderField: "Content-Length")
            request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
            let allowed = CharacterSet.alphanumerics.intersection(.init(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"))
                .union(.init(charactersIn: "-_.~"))
            request.setValue(file.lastPathComponent.addingPercentEncoding(withAllowedCharacters: allowed), forHTTPHeaderField: "X-Transfer-Name")
            progress(index, files.count, 0, Int64(size))
            let updates = TransferProgress { done, total in progress(index, files.count, done, total) }
            let (body, response) = try await session.upload(for: request, fromFile: file, delegate: updates)
            guard let http = response as? HTTPURLResponse, http.statusCode == 201 else {
                let message = String(data: Data(body.prefix(256)), encoding: .utf8) ?? ""
                throw failure(message.isEmpty ? "PC không nhận được tệp." : message)
            }
            progress(index + 1, files.count, 0, 0)
        }
    }
}

struct TransferView: View {
    let accounts: [Account]
    @StateObject private var receiver = PhoneReceiver()
    @Environment(\.scenePhase) private var phase
    @State private var scanner = false
    @State private var picker = false
    @State private var link: TransferLink?
    @State private var sending: Task<Void, Never>?
    @State private var fraction = 0.0
    @State private var message = ""

    var body: some View {
        Form {
            Section {
                Button { Task { await scan() } } label: {
                    Label("Gửi", systemImage: "qrcode.viewfinder").font(.title3.bold())
                        .frame(maxWidth: .infinity, minHeight: 44)
                }
                .buttonStyle(.borderedProminent)
                .disabled(sending != nil)
                Button {
                    if receiver.active { receiver.stop() } else { receiver.start() }
                } label: {
                    Label(receiver.active ? "Dừng nhận" : "Nhận", systemImage: "arrow.down.to.line")
                        .font(.title3.bold()).frame(maxWidth: .infinity, minHeight: 44)
                }.buttonStyle(.bordered)
            }
            if let link {
                Section("Gửi tệp tới PC") {
                    Text(link.host.absoluteString).font(.footnote)
                    if sending != nil {
                        ProgressView(value: fraction)
                        Button("Hủy gửi", role: .cancel) { sending?.cancel() }
                    } else { Button("Chọn tệp và gửi") { picker = true } }
                }
            }
            if !receiver.status.isEmpty {
                Section("Nhận qua Wi-Fi") {
                    Text(receiver.status)
                    if receiver.active { Text("Trên PC, vào Gửi → LocalSend và chọn TranferIt iPhone.") }
                    Text("Tệp → Trên iPhone → TranferIt → Download").font(.footnote).foregroundStyle(.secondary)
                }
            }
            if !message.isEmpty { Text(message).font(.footnote) }
        }
        .navigationTitle("Truyền tệp")
        .sheet(isPresented: $scanner, onDismiss: { if link != nil { picker = true } }) {
            NavigationStack {
                QRScanner { value in
                    do { link = try TransferLink(value); message = "" }
                    catch { message = error.localizedDescription }
                    scanner = false
                } onError: { error in
                    message = error
                    scanner = false
                }
                .navigationTitle("Quét mã nhận trên PC")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { Button("Hủy") { scanner = false } }
            }
        }
        .fileImporter(isPresented: $picker, allowedContentTypes: [.data], allowsMultipleSelection: true) { result in
            switch result {
            case .success(let files): send(files)
            case .failure(let error): message = error.localizedDescription
            }
        }
        .alert(item: $receiver.prompt) { offer in
            Alert(title: Text("Nhận tệp từ " + offer.sender),
                  message: Text("\(offer.names.count) tệp · " + offer.names.prefix(4).joined(separator: ", ")),
                  primaryButton: .default(Text("Nhận")) { receiver.decide(true) },
                  secondaryButton: .cancel(Text("Từ chối")) { receiver.decide(false) })
        }
        .onChange(of: phase) { if $0 == .background, receiver.active { receiver.stop() } }
        .onDisappear { if receiver.active { receiver.stop() } }
    }

    private func scan() async {
        guard await AVCaptureDevice.requestAccess(for: .video) else {
            message = "Cho phép TranferIt dùng Camera trong Cài đặt iPhone để quét mã QR."
            return
        }
        link = nil
        scanner = true
    }

    private func send(_ files: [URL]) {
        guard let link, sending == nil, !files.isEmpty else { return }
        fraction = 0
        let certificate = accounts.first { $0.url == link.host }?.certificate
        sending = Task {
            defer { sending = nil }
            do {
                try await link.push(files, certificate: certificate) { done, count, bytes, total in
                    Task { @MainActor in
                        guard sending != nil else { return }
                        let part = total > 0 ? Double(bytes) / Double(total) : 0
                        fraction = min(1, (Double(done) + part) / Double(count))
                        message = "\(done)/\(count) tệp"
                    }
                }
                message = "Đã gửi \(files.count) tệp."
            } catch {
                message = Task.isCancelled ? "Đã hủy gửi." : connectionMessage(error)
            }
        }
    }
}

private struct QRScanner: UIViewControllerRepresentable {
    let scanned: (String) -> Void
    let onError: (String) -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        ScannerController(scanned: scanned, onError: onError)
    }

    func updateUIViewController(_ controller: ScannerController, context: Context) {}
}

private final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
    private let capture = AVCaptureSession()
    private let queue = DispatchQueue(label: "app.tranferit.qr", qos: .userInitiated)
    private let scanned: (String) -> Void
    private let onError: (String) -> Void
    private var layer: AVCaptureVideoPreviewLayer?
    private var read = false

    init(scanned: @escaping (String) -> Void, onError: @escaping (String) -> Void) {
        self.scanned = scanned
        self.onError = onError
        super.init(nibName: nil, bundle: nil)
    }

    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .black
        guard let camera = AVCaptureDevice.default(for: .video), let input = try? AVCaptureDeviceInput(device: camera),
              capture.canAddInput(input) else {
            DispatchQueue.main.async { self.onError("Camera không khả dụng.") }
            return
        }
        capture.addInput(input)
        let output = AVCaptureMetadataOutput()
        guard capture.canAddOutput(output) else {
            DispatchQueue.main.async { self.onError("Không thể đọc mã QR.") }
            return
        }
        capture.addOutput(output)
        output.setMetadataObjectsDelegate(self, queue: .main)
        output.metadataObjectTypes = [.qr]
        let preview = AVCaptureVideoPreviewLayer(session: capture)
        preview.videoGravity = .resizeAspectFill
        view.layer.insertSublayer(preview, at: 0)
        layer = preview
        queue.async { [capture] in capture.startRunning() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        layer?.frame = view.bounds
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        queue.async { [capture] in if capture.isRunning { capture.stopRunning() } }
    }

    func metadataOutput(_ output: AVCaptureMetadataOutput, didOutput metadataObjects: [AVMetadataObject],
                        from connection: AVCaptureConnection) {
        guard !read, let value = (metadataObjects.first as? AVMetadataMachineReadableCodeObject)?.stringValue else { return }
        read = true
        scanned(value)
    }
}
