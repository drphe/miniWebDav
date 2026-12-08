import BackgroundTasks
import CryptoKit
import Security
import SwiftUI
import UniformTypeIdentifiers

@main
@MainActor
struct TranferItApp: App {
    static let refreshID = "app.tranferit.ios.refresh"
    @StateObject private var model = AppModel()
    @Environment(\.scenePhase) private var phase

    var body: some Scene {
        WindowGroup {
            Group {
                if let account = model.account {
                    TabView {
                        NavigationStack {
                            LibraryView(account: account, folder: account.url, title: "TranferIt")
                        }
                        .tabItem { Label("Thư mục", systemImage: "folder") }

                        NavigationStack { SyncView(model: model, account: account) }
                            .tabItem { Label("Đồng bộ", systemImage: "arrow.triangle.2.circlepath") }

                        NavigationStack {
                            Form {
                                LabeledContent("Máy chủ", value: account.url.absoluteString)
                                LabeledContent("Tài khoản", value: account.user)
                                if account.certificate != nil {
                                    Label("Đã lưu CA xác minh cho máy chủ này", systemImage: "checkmark.shield")
                                }
                                Button("Đăng xuất", role: .destructive) { model.signOut() }
                                    .disabled(model.syncing)
                            }
                            .navigationTitle("Tài khoản")
                        }
                        .tabItem { Label("Tài khoản", systemImage: "person.crop.circle") }
                    }
                } else {
                    NavigationStack { LoginView(model: model) }
                }
            }
            .tint(Color(red: 0.04, green: 0.42, blue: 0.39))
            .onChange(of: phase) { if $0 == .background { model.schedule() } }
            .task(id: phase == .active && model.account != nil && model.settings.automatic && !model.settings.share.isEmpty) {
                guard phase == .active, model.account != nil, model.settings.automatic, !model.settings.share.isEmpty else { return }
                while !Task.isCancelled {
                    await model.sync()
                    do { try await Task.sleep(nanoseconds: 5 * 60 * 1_000_000_000) }
                    catch { return }
                }
            }
        }
        .backgroundTask(.appRefresh(Self.refreshID)) {
            await model.runBackground()
        }
    }
}

@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var account = AccountStore.load()
    @Published var settings = SyncSettings()
    @Published var status = ""
    @Published var syncing = false

    init() {
        if let account { settings = .load(account) }
    }

    func connect(_ next: Account) async throws {
        _ = try await DAV(next).list(next.url)
        try AccountStore.save(next)
        settings = .load(next)
        account = next
    }

    func signOut() {
        do {
            try AccountStore.clear()
            BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: TranferItApp.refreshID)
            account = nil
            settings = .init()
            status = ""
        } catch {
            status = error.localizedDescription
        }
    }

    func updateSettings() {
        if let account { settings.save(account) }
        schedule()
    }

    func schedule() {
        let identifier = TranferItApp.refreshID
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: identifier)
        guard account != nil, settings.automatic, !settings.share.isEmpty else { return }
        let request = BGAppRefreshTaskRequest(identifier: identifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    func runBackground() async {
        schedule()
        if settings.automatic, !settings.share.isEmpty { await sync() }
    }

    func sync() async {
        guard !syncing, let account, !settings.share.isEmpty, !Task.isCancelled else { return }
        let selected = settings
        syncing = true
        defer { syncing = false }
        do {
            let result = try await FolderSync.start(DAV(account), selected)
            status = result.summary
        } catch {
            if !Task.isCancelled { status = connectionMessage(error) }
        }
    }
}

private func connectionMessage(_ error: Error) -> String {
    let problem = error as NSError
    guard problem.domain == NSURLErrorDomain else { return error.localizedDescription }
    switch problem.code {
    case NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasUnknownRoot,
         NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateNotYetValid,
         NSURLErrorSecureConnectionFailed, NSURLErrorCancelled:
        return "Không xác minh được HTTPS (\(problem.code)). Kiểm tra IP trong tab Kết nối, làm mới máy chủ nếu IP đổi, rồi dùng CA đúng của máy này. Bạn có thể nạp CA đã đối chiếu SHA-256 ngay trong app."
    case NSURLErrorCannotConnectToHost, NSURLErrorNotConnectedToInternet, NSURLErrorTimedOut:
        return "Không kết nối được máy chủ. Kiểm tra iPhone cùng Wi-Fi, quyền Mạng cục bộ của TranferIt và cổng máy chủ."
    default: return error.localizedDescription
    }
}

struct LoginView: View {
    @ObservedObject var model: AppModel
    @State private var address = ""
    @State private var user = ""
    @State private var password = ""
    @State private var expectedHash = ""
    @State private var certificate: Data?
    @State private var importing = false
    @State private var loading = false
    @State private var message = ""

    var body: some View {
        Form {
            Section("Kết nối máy chủ") {
                TextField("http://192.168.1.10:8080", text: $address)
                    .accessibilityLabel("Địa chỉ máy chủ")
                    .keyboardType(.URL).textContentType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField("Tên đăng nhập", text: $user)
                    .textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled()
                SecureField("Mật khẩu", text: $password).textContentType(.password)
                Button { Task { await connect() } } label: {
                    if loading { ProgressView() }
                    else { Label("Đăng nhập", systemImage: "arrow.right.circle") }
                }
                .disabled(loading || address.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || user.isEmpty || password.isEmpty)
            }
            Section {
                DisclosureGroup("Chứng chỉ HTTPS nội bộ") {
                    Text("Trong TranferIt trên máy tính, mở tab Kết nối. Tải tệp CA và đối chiếu với mã SHA-256 hiện trên máy đó.")
                        .font(.footnote).foregroundStyle(.secondary)
                    TextField("SHA-256 trên máy tính", text: $expectedHash)
                        .textInputAutocapitalization(.never).autocorrectionDisabled()
                        .disabled(certificate != nil)
                    if certificate != nil {
                        Label("Khớp SHA-256", systemImage: "checkmark.shield")
                        Button("Gỡ chứng chỉ đã chọn") { certificate = nil }
                    } else {
                        Button("Chọn tệp chứng chỉ .cer") { importing = true }
                            .disabled(expectedHash.filter { !$0.isWhitespace && $0 != ":" }.count != 64)
                    }
                }
            }
            if !message.isEmpty {
                Section { Text(message).foregroundStyle(.red) }
            }
        }
        .navigationTitle("TranferIt")
        .fileImporter(isPresented: $importing, allowedContentTypes: [.data]) { result in
            do {
                let url = try result.get()
                let accessed = url.startAccessingSecurityScopedResource()
                defer { if accessed { url.stopAccessingSecurityScopedResource() } }
                let data = try Data(contentsOf: url)
                guard data.count <= 65536, SecCertificateCreateWithData(nil, data as CFData) != nil else {
                    throw failure("Hãy chọn tệp TranferIt-Local-CA.cer.")
                }
                let parsed = expectedHash.filter { !$0.isWhitespace && $0 != ":" }.lowercased()
                let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
                guard actual == parsed else {
                    throw failure("SHA-256 không khớp mã trên máy tính. Hãy kiểm tra lại tệp CA.")
                }
                certificate = data
                message = ""
            } catch { message = connectionMessage(error) }
        }
    }

    private func connect() async {
        guard !loading else { return }
        loading = true
        defer { loading = false }
        do {
            guard !user.contains(":") else { throw failure("Tên đăng nhập không được chứa dấu hai chấm.") }
            let url = try Account.endpoint(address)
            if certificate != nil, url.scheme != "https" {
                throw failure("Dùng địa chỉ HTTPS khi cấu hình chứng chỉ.")
            }
            try await model.connect(Account(url: url, user: user, password: password, certificate: certificate))
        } catch { message = connectionMessage(error) }
    }
}

struct SyncView: View {
    @ObservedObject var model: AppModel
    let account: Account
    @State private var shares: [String] = []
    @State private var message = ""

    var body: some View {
        Form {
            Section {
                Picker("Thư mục máy chủ", selection: $model.settings.share) {
                    Text("Chọn thư mục Sync").tag("")
                    if !model.settings.share.isEmpty, !shares.contains(model.settings.share) {
                        Text(model.settings.share + " (chưa tìm thấy)").tag(model.settings.share)
                    }
                    ForEach(shares, id: \.self) { Text($0).tag($0) }
                }
                Picker("Chiều đồng bộ", selection: $model.settings.direction) {
                    ForEach(SyncDirection.allCases) { Text($0.title).tag($0) }
                }
                Toggle("Tự động đồng bộ", isOn: $model.settings.automatic)
                Button("Đồng bộ ngay") { Task { await model.sync() } }
                    .disabled(model.settings.share.isEmpty || !shares.contains(model.settings.share))
                if model.syncing { ProgressView("Đang đồng bộ…") }
                if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
                if !model.status.isEmpty { Text(model.status).foregroundStyle(.secondary) }
            } footer: {
                Text("Tự đồng bộ khi mở app và định kỳ khi đang dùng. iOS quyết định lúc chạy nền. Đồng bộ giữ tệp đã xóa ở phía còn lại và báo các tệp cùng tên có nội dung xung đột.")
            }
            if !model.settings.share.isEmpty {
                Section("Thư mục trên iPhone") {
                    let folder = FolderSync.localFolder(account, model.settings.share)
                    Text("Tệp → Trên iPhone → TranferIt → \(folder.deletingLastPathComponent().lastPathComponent) → \(folder.lastPathComponent)")
                }
            }
        }
        .disabled(model.syncing)
        .navigationTitle("Đồng bộ")
        .toolbar {
            Button { Task { await load() } } label: { Label("Làm mới", systemImage: "arrow.clockwise") }
        }
        .task { await load() }
        .onChange(of: model.settings) { _ in model.updateSettings() }
    }

    private func load() async {
        do {
            shares = try await DAV(account).syncShares()
            message = shares.isEmpty ? "Thêm thư mục loại Sync trong TranferIt trên Windows rồi kết nối qua LAN." : ""
        } catch { message = connectionMessage(error) }
    }
}

struct LibraryView: View {
    let account: Account
    let folder: URL
    let title: String
    @State private var items: [DAVEntry] = []
    @State private var message = ""
    @State private var busy = false
    @State private var uploading = false
    @State private var shareFile: URL?

    var body: some View {
        List {
            if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
            if busy { ProgressView() }
            if let shareFile { ShareLink(item: shareFile) { Label("Lưu hoặc chia sẻ tệp đã tải", systemImage: "square.and.arrow.up") } }
            ForEach(items) { item in
                if item.directory {
                    NavigationLink {
                        LibraryView(account: account, folder: item.url, title: item.name)
                    } label: {
                        Label(item.name, systemImage: "folder")
                    }
                } else {
                    Button { Task { await download(item) } } label: {
                        Label(item.name, systemImage: "doc")
                    }
                    .disabled(busy)
                }
            }
        }
        .navigationTitle(title)
        .refreshable { await load() }
        .task { await load() }
        .toolbar {
            if account.url != folder {
                Button { uploading = true } label: { Label("Tải tệp lên", systemImage: "plus") }
                    .disabled(busy)
            }
        }
        .fileImporter(isPresented: $uploading, allowedContentTypes: [.data]) { result in
            Task { await upload(result) }
        }
    }

    private func load() async {
        do {
            items = try await DAV(account).list(folder)
            message = items.isEmpty ? "Thư mục trống." : ""
        } catch {
            if !Task.isCancelled { message = connectionMessage(error) }
        }
    }

    private func download(_ item: DAVEntry) async {
        busy = true
        defer { busy = false }
        do {
            let files = FileManager.default
            let transferFolder = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
            try files.createDirectory(at: transferFolder, withIntermediateDirectories: false)
            let target = transferFolder.appendingPathComponent(item.name)
            let temporary = try await DAV(account).download(item.url)
            defer { try? files.removeItem(at: temporary) }
            try files.moveItem(at: temporary, to: target)
            if let shareFile { try? files.removeItem(at: shareFile.deletingLastPathComponent()) }
            shareFile = target
            message = ""
        } catch { message = connectionMessage(error) }
    }

    private func upload(_ result: Result<URL, Error>) async {
        busy = true
        defer { busy = false }
        do {
            let file = try result.get()
            let accessed = file.startAccessingSecurityScopedResource()
            defer { if accessed { file.stopAccessingSecurityScopedResource() } }
            _ = try await DAV(account).upload(file, to: folder.appendingPathComponent(file.lastPathComponent))
            await load()
        } catch { message = connectionMessage(error) }
    }
}
