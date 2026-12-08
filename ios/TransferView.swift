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
            throw failure(tr("Mã QR không phải liên kết nhận của TranferIt."))
        }
        let path = scanned.path.split(separator: "/")
        guard path.count == 2, path.first == ".transfer", path[1].utf8.count == 32,
              path[1].utf8.allSatisfy({ (48...57).contains($0) || (65...90).contains($0) ||
                  (97...122).contains($0) || $0 == 45 || $0 == 95 }) else {
            throw failure(tr("Hãy quét mã QR ở chế độ Nhận của TranferIt trên PC."))
        }
        parts.path = "/.transfer/" + path[1] + "/"
        guard let endpoint = parts.url else { throw failure(tr("Mã QR không hợp lệ.")) }
        parts.path = "/"
        guard let root = parts.url else { throw failure(tr("Địa chỉ PC không hợp lệ.")) }
        self.endpoint = endpoint
        host = root
    }

    func push(_ files: [URL], certificates: [Data],
              progress: @escaping @Sendable (Int, Int, Int64, Int64) -> Void) async throws {
        let config = URLSessionConfiguration.ephemeral
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 120
        config.timeoutIntervalForResource = 6 * 60 * 60
        let trust = DAVSessionDelegate(transferHost: host, certificates: certificates)
        let session = URLSession(configuration: config, delegate: trust, delegateQueue: nil)
        defer { session.invalidateAndCancel() }

        struct Status: Decodable { let upload: Bool; let destination: Bool }
        let (data, response) = try await session.data(for: URLRequest(url: endpoint.appendingPathComponent("state"), timeoutInterval: 15))
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              let status = try? JSONDecoder().decode(Status.self, from: data), status.upload, status.destination else {
            throw failure(tr("Mã đã hết hạn hoặc PC chưa mở Nhận và chọn thư mục lưu."))
        }
        var kind = URLRequest(url: endpoint.appendingPathComponent("kind"), timeoutInterval: 15)
        kind.httpMethod = "PUT"
        kind.httpBody = Data("file".utf8)
        let (_, updated) = try await session.data(for: kind)
        guard let kindResponse = updated as? HTTPURLResponse, (200..<300).contains(kindResponse.statusCode) else {
            throw failure(tr("PC chưa sẵn sàng nhận tệp."))
        }
        for (index, file) in files.enumerated() {
            try Task.checkCancellation()
            let accessed = file.startAccessingSecurityScopedResource()
            defer { if accessed { file.stopAccessingSecurityScopedResource() } }
            let metadata = try file.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
            guard metadata.isRegularFile == true, let size = metadata.fileSize else { throw failure(tr("Chỉ có thể gửi tệp.")) }
            var request = URLRequest(url: endpoint)
            request.httpMethod = "PUT"
            request.setValue(String(size), forHTTPHeaderField: "Content-Length")
            request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
            let allowed = CharacterSet.alphanumerics.intersection(.init(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"))
                .union(.init(charactersIn: "-_.~"))
            request.setValue(file.lastPathComponent.addingPercentEncoding(withAllowedCharacters: allowed), forHTTPHeaderField: "X-Transfer-Name")
            progress(index, files.count, 0, Int64(size))
            let updates = TransferProgress(trust: trust) { done, total in
                progress(index, files.count, done, total > 0 ? total : Int64(size))
            }
            let (body, response) = try await session.upload(for: request, fromFile: file, delegate: updates)
            guard let http = response as? HTTPURLResponse, http.statusCode == 201 else {
                let message = String(data: Data(body.prefix(256)), encoding: .utf8) ?? ""
                throw failure(message.isEmpty ? "PC không nhận được tệp." : message)
            }
            progress(index + 1, files.count, 0, 0)
        }
    }
}

func transferCertificateKey(_ host: URL) -> String {
    "qrCA." + (host.host?.lowercased() ?? "") + ":" + String(host.port ?? 443)
}

struct NetworkMeter {
    var bytes: Int64 = 0
    var total: Int64
    private let start = ProcessInfo.processInfo.systemUptime

    init(total: Int64) { self.total = total }

    var fraction: Double { min(1, max(0, Double(bytes) / Double(max(total, 1)))) }

    var detail: String {
        let sizes = StorageTools.display(bytes) + (total > 0 ? " / " + StorageTools.display(total) : "")
        guard let rate else { return sizes }
        return sizes + " · " + StorageTools.display(Int64(rate)) + "/s"
    }

    var remaining: String? {
        guard total > bytes, let rate else { return nil }
        let seconds = Int(min(Double(Int.max / 2), ceil(Double(total - bytes) / rate)))
        if seconds >= 3600 { return String(format: tr("Còn khoảng %d giờ %d phút"), seconds / 3600, seconds % 3600 / 60) }
        if seconds >= 60 { return String(format: tr("Còn khoảng %d phút %d giây"), seconds / 60, seconds % 60) }
        return String(format: tr("Còn khoảng %d giây"), seconds)
    }

    private var rate: Double? {
        let elapsed = ProcessInfo.processInfo.systemUptime - start
        return elapsed >= 1 && bytes > 0 ? Double(bytes) / elapsed : nil
    }
}

struct TransferView: View {
    let accounts: [Account]
    @StateObject private var receiver = PhoneReceiver()
    @Environment(\.scenePhase) private var phase
    @State private var panel: Panel?
    @State private var chosen: [URL] = []
    @State private var link: TransferLink?
    @State private var sending: Task<Void, Never>?
    @State private var outbound: NetworkMeter?
    @State private var sent = 0
    @State private var message = ""
    @State private var certificate: LocalCertificate?
    @State private var loadingCertificate = false
    @State private var setupPort = ""
    @State private var needsCertificate = false

    private enum Panel: String, Identifiable {
        case scanner, files, trust
        var id: String { rawValue }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 22) {
                HStack(spacing: 14) {
                    Button { Task { await scan() } } label: {
                        transferCard(tr("Gửi"), detail: tr("Quét QR trên PC"), symbol: "arrow.up.right", color: .teal)
                    }.buttonStyle(.plain).disabled(sending != nil)
                    Button {
                        if receiver.active { receiver.stop() } else { receiver.start() }
                    } label: {
                        transferCard(receiver.active ? "Dừng nhận" : "Nhận",
                                     detail: receiver.active ? "Đang chờ tệp" : "Nhận qua Wi-Fi",
                                     symbol: receiver.active ? "stop.fill" : "arrow.down.left", color: .blue)
                    }.buttonStyle(.plain)
                }
                if let link { sendPanel(link) }
                if !receiver.status.isEmpty {
                    VStack(alignment: .leading, spacing: 10) {
                        Label(receiver.status, systemImage: "arrow.down.to.line").font(.subheadline.weight(.semibold))
                        if let meter = receiver.progress { meterView(meter) }
                        if receiver.active && receiver.progress == nil {
                            Text("Trên PC, chọn Gửi → LocalSend → TranferIt iPhone.")
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                        Text("Tệp → Trên iPhone → TranferIt → Download")
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                }
                if !message.isEmpty { Text(message).font(.footnote).foregroundStyle(.secondary) }
            }
            .padding(.horizontal, 20)
            .padding(.vertical, 16)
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
                } cancel: { panel = nil }
            case .trust:
                if let certificate { certificatePanel(certificate) }
            }
        }
        .alert(item: $receiver.prompt) { offer in
            Alert(title: Text(tr("Nhận tệp từ ") + offer.sender),
                  message: Text(String(format: tr("%lld tệp · "), offer.names.count) + offer.names.prefix(4).joined(separator: ", ")),
                  primaryButton: .default(Text("Nhận")) { receiver.decide(true) },
                  secondaryButton: .cancel(Text("Từ chối")) { receiver.decide(false) })
        }
        .onChange(of: sending != nil || receiver.progress != nil) { UIApplication.shared.isIdleTimerDisabled = $0 }
        .onChange(of: phase) {
            if $0 == .background, receiver.active { receiver.stop() }
        }
        .onDisappear {
            UIApplication.shared.isIdleTimerDisabled = false
            if receiver.active { receiver.stop() }
        }
    }

    private func sendPanel(_ link: TransferLink) -> some View {
        VStack(alignment: .leading, spacing: 13) {
            Label(link.host.absoluteString, systemImage: "desktopcomputer")
                .font(.subheadline.weight(.semibold)).textSelection(.enabled)
            if sending != nil {
                Text("\(sent)/\(chosen.count) tệp đã gửi").font(.footnote).monospacedDigit()
                if let outbound { meterView(outbound) }
                else { ProgressView("Đang kết nối…").font(.footnote) }
                Button("Hủy gửi", role: .cancel) { sending?.cancel() }.buttonStyle(.bordered)
            } else {
                Button { panel = .files } label: { Label("Chọn tệp", systemImage: "folder") }
                    .buttonStyle(.bordered)
                ForEach(chosen, id: \.self) { file in
                    Label(file.lastPathComponent, systemImage: "doc").lineLimit(2).font(.subheadline)
                }
                if !chosen.isEmpty {
                    Button { send(chosen) } label: {
                        HStack {
                            Label("Gửi \(chosen.count) tệp", systemImage: "paperplane.fill")
                            Spacer()
                            Image(systemName: "arrow.right")
                        }
                        .font(.headline).foregroundStyle(.white)
                        .padding(.horizontal, 19).frame(minHeight: 54)
                        .background(
                            LinearGradient(colors: [Color(red: 0.06, green: 0.52, blue: 0.51), Color(red: 0.02, green: 0.34, blue: 0.42)],
                                           startPoint: .topLeading, endPoint: .bottomTrailing),
                            in: RoundedRectangle(cornerRadius: 18)
                        )
                    }.buttonStyle(.plain)
                }
                if link.host.scheme == "https" {
                    Button { Task { await fetchCertificate(link.host) } } label: {
                        Label(loadingCertificate ? "Đang tải chứng chỉ…" : "Cài chứng chỉ cho PC này", systemImage: "checkmark.shield")
                            .font(.footnote.weight(needsCertificate ? .semibold : .regular))
                    }.disabled(loadingCertificate)
                    if needsCertificate {
                        TextField("Cổng cài chứng chỉ (nếu cần)", text: $setupPort)
                            .keyboardType(.numberPad).textFieldStyle(.roundedBorder)
                    }
                }
            }
        }
    }

    private func certificatePanel(_ candidate: LocalCertificate) -> some View {
        NavigationStack {
            Form {
                Section("Địa chỉ PC") { Text(candidate.host.absoluteString) }
                Section("SHA-256") {
                    Text(candidate.fingerprint).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
                    Text("Đối chiếu mã với tab Kết nối trên PC, rồi xác nhận cài cho địa chỉ này.").font(.footnote)
                }
                Button("Mã khớp · Cài chứng chỉ") {
                    UserDefaults.standard.set(candidate.data, forKey: transferCertificateKey(candidate.host))
                    needsCertificate = false
                    message = tr("Đã lưu chứng chỉ cho PC này. Bấm Gửi để thử lại.")
                    panel = nil
                }.buttonStyle(.borderedProminent)
            }
            .tranferGlassPage()
            .navigationTitle("Chứng chỉ PC")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Hủy") { panel = nil } } }
        }
        .presentationDetents([.medium, .large])
    }

    private func meterView(_ meter: NetworkMeter) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ProgressView(value: meter.fraction)
            Text(meter.detail).monospacedDigit().font(.footnote).foregroundStyle(.secondary)
            if let eta = meter.remaining { Text(eta).font(.footnote.weight(.semibold)).monospacedDigit() }
        }
    }

    private func transferCard(_ title: String, detail: String, symbol: String, color: Color) -> some View {
        VStack(alignment: .leading, spacing: 11) {
            Image(systemName: symbol)
                .font(.title2.weight(.semibold)).foregroundStyle(color)
                .frame(width: 43, height: 43)
                .background(color.opacity(0.11), in: Circle())
            Text(title).font(.title3.bold()).foregroundStyle(.primary)
            Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(2)
        }
        .frame(maxWidth: .infinity, minHeight: 103, alignment: .topLeading)
        .padding(16)
        .background { GlassSurface(radius: 24) }
        .contentShape(RoundedRectangle(cornerRadius: 24))
    }

    private func scan() async {
        guard await AVCaptureDevice.requestAccess(for: .video) else {
            message = tr("Cho phép TranferIt dùng Camera trong Cài đặt iPhone để quét mã QR.")
            return
        }
        link = nil
        chosen = []
        certificate = nil
        setupPort = ""
        needsCertificate = false
        panel = .scanner
    }

    private func fetchCertificate(_ host: URL) async {
        let port = Int(setupPort)
        if !setupPort.isEmpty, port.map({ !(1...65535).contains($0) }) ?? true {
            message = tr("Cổng cài chứng chỉ phải từ 1 đến 65535.")
            return
        }
        loadingCertificate = true
        defer { loadingCertificate = false }
        do {
            certificate = try await LocalCertificate.download(from: host, setupPort: port)
            panel = .trust
        } catch { message = connectionMessage(error) }
    }

    private func send(_ files: [URL]) {
        guard let link, sending == nil, !files.isEmpty else { return }
        outbound = nil
        sent = 0
        message = ""
        let pinned = UserDefaults.standard.data(forKey: transferCertificateKey(link.host))
        let anchors = pinned.map { [$0] } ?? Array(Set(accounts.compactMap(\.certificate)))
        sending = Task {
            defer { sending = nil; outbound = nil }
            do {
                try await link.push(files, certificates: anchors) { done, _, bytes, total in
                    Task { @MainActor in
                        guard sending != nil, done >= sent else { return }
                        if done > sent || outbound == nil {
                            outbound = total > 0 ? NetworkMeter(total: total) : nil
                        }
                        sent = done
                        outbound?.bytes = bytes
                    }
                }
                chosen = []
                message = String(format: tr("Đã gửi %d tệp."), files.count)
            } catch {
                let code = (error as? URLError)?.code
                let trustErrors: Set<URLError.Code> = [.serverCertificateUntrusted, .serverCertificateHasUnknownRoot,
                                                       .serverCertificateHasBadDate, .serverCertificateNotYetValid,
                                                       .secureConnectionFailed, .cancelled]
                needsCertificate = !Task.isCancelled && link.host.scheme == "https" && code.map { trustErrors.contains($0) } == true
                if needsCertificate {
                    message = tr("Chưa xác minh được chứng chỉ của địa chỉ PC trong QR. Bấm Cài chứng chỉ cho PC này rồi thử lại.")
                } else {
                    message = Task.isCancelled ? "Đã hủy gửi." : connectionMessage(error)
                }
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

struct QRScanner: UIViewControllerRepresentable {
    let scanned: (String) -> Void
    let onError: (String) -> Void

    func makeUIViewController(context: Context) -> ScannerController {
        ScannerController(scanned: scanned, onError: onError)
    }

    func updateUIViewController(_ controller: ScannerController, context: Context) {}
}

final class ScannerController: UIViewController, AVCaptureMetadataOutputObjectsDelegate {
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
            DispatchQueue.main.async { self.onError(tr("Camera không khả dụng.")) }
            return
        }
        capture.addInput(input)
        let output = AVCaptureMetadataOutput()
        guard capture.canAddOutput(output) else {
            DispatchQueue.main.async { self.onError(tr("Không thể đọc mã QR.")) }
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
