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
    @State private var panel: Panel?
    @State private var chosen: [URL] = []

    private enum Panel: String, Identifiable {
        case scanner, files
        var id: String { rawValue }
    }
    @State private var link: TransferLink?
    @State private var sending: Task<Void, Never>?
    @State private var fraction = 0.0
    @State private var message = ""

    var body: some View {
        Form {
            Section {
                HStack(spacing: 14) {
                    Button { Task { await scan() } } label: {
                        transferCard("Gửi", detail: "Quét QR trên PC", symbol: "arrow.up.right", color: .teal)
                    }
                    .buttonStyle(.plain)
                    .disabled(sending != nil)
                    Button {
                        if receiver.active { receiver.stop() } else { receiver.start() }
                    } label: {
                        transferCard(receiver.active ? "Dừng nhận" : "Nhận",
                                     detail: receiver.active ? "Đang chờ tệp" : "Nhận qua Wi-Fi",
                                     symbol: receiver.active ? "stop.fill" : "arrow.down.left", color: .blue)
                    }
                    .buttonStyle(.plain)
                }
                .listRowInsets(EdgeInsets(top: 10, leading: 0, bottom: 12, trailing: 0))
                .listRowBackground(Color.clear)
                .listRowSeparator(.hidden)
            }
            if let link {
                Section("Gửi tệp tới PC") {
                    Text(link.host.absoluteString).font(.footnote)
                    if sending != nil {
                        ProgressView(value: fraction)
                        Button("Hủy gửi", role: .cancel) { sending?.cancel() }
                    } else {
                        Button { panel = .files } label: { Label("Chọn tệp", systemImage: "folder") }
                        if !chosen.isEmpty {
                            ForEach(chosen, id: \.self) { file in
                                Label(file.lastPathComponent, systemImage: "doc").lineLimit(2)
                            }
                            Button { send(chosen) } label: {
                                Label("Gửi \(chosen.count) tệp", systemImage: "paperplane.fill")
                            }
                            .buttonStyle(.borderedProminent)
                        }
                    }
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
        .tranferGlassPage()
        .navigationTitle("Truyền tệp")
        .sheet(item: $panel) { shown in
            switch shown {
            case .scanner:
                NavigationStack {
                    QRScanner { value in
                        do { link = try TransferLink(value); message = "" }
                        catch { message = error.localizedDescription }
                        panel = nil
                    } onError: { error in
                        message = error
                        panel = nil
                    }
                    .navigationTitle("Quét mã nhận trên PC")
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar { Button("Hủy") { panel = nil } }
                }
            case .files:
                TransferDocumentPicker { files in
                    chosen = files
                    panel = nil
                } cancel: {
                    panel = nil
                }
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

    private func transferCard(_ title: String, detail: String, symbol: String, color: Color) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Image(systemName: symbol)
                .font(.title2.weight(.semibold))
                .foregroundStyle(color)
                .frame(width: 46, height: 46)
                .background(color.opacity(0.15), in: RoundedRectangle(cornerRadius: 15))
            Text(title).font(.title3.bold()).foregroundStyle(.primary)
            Text(detail).font(.caption).foregroundStyle(.secondary)
                .lineLimit(2)
        }
        .frame(maxWidth: .infinity, minHeight: 128, alignment: .topLeading)
        .padding(16)
        .background { GlassSurface(radius: 22) }
        .contentShape(RoundedRectangle(cornerRadius: 22))
    }

    private func scan() async {
        guard await AVCaptureDevice.requestAccess(for: .video) else {
            message = "Cho phép TranferIt dùng Camera trong Cài đặt iPhone để quét mã QR."
            return
        }
        link = nil
        chosen = []
        panel = .scanner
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
                chosen = []
                message = "Đã gửi \(files.count) tệp."
            } catch {
                message = Task.isCancelled ? "Đã hủy gửi." : connectionMessage(error)
            }
        }
    }
}

private struct TransferDocumentPicker: UIViewControllerRepresentable {
    let picked: ([URL]) -> Void
    let cancel: () -> Void

    func makeUIViewController(context: Context) -> UIDocumentPickerViewController {
        let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
        picker.allowsMultipleSelection = true
        picker.delegate = context.coordinator
        picker.shouldShowFileExtensions = true
        return picker
    }

    func updateUIViewController(_ controller: UIDocumentPickerViewController, context: Context) {}

    func makeCoordinator() -> Coordinator { Coordinator(picked: picked, cancel: cancel) }

    final class Coordinator: NSObject, UIDocumentPickerDelegate {
        let picked: ([URL]) -> Void
        let cancel: () -> Void

        init(picked: @escaping ([URL]) -> Void, cancel: @escaping () -> Void) {
            self.picked = picked
            self.cancel = cancel
        }

        func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
            picked(urls)
        }

        func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) { cancel() }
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
