import BackgroundTasks
import LocalAuthentication
import Photos
import QuickLook
import SwiftUI
import UniformTypeIdentifiers

@main
@MainActor
struct TranferItApp: App {
    static let refreshID = "app.tranferit.ios.refresh"
    @StateObject private var model = AppModel()
    @Environment(\.scenePhase) private var phase
    @AppStorage("theme") private var theme = "system"
    @AppStorage("language") private var language = "vi"

    var body: some Scene {
        WindowGroup {
            Group {
                if model.locked {
                    VStack(alignment: .center, spacing: 18) {
                        Image(systemName: "lock.shield").font(.system(size: 42))
                        Text("TranferIt").font(.largeTitle.bold())
                        Button("Mở khóa") { Task { await model.unlock() } }.buttonStyle(.borderedProminent)
                        if !model.error.isEmpty { Text(model.error).foregroundStyle(.secondary) }
                    }
                    .padding()
                    .task { await model.unlock() }
                } else if let account = model.account {
                    TabView {
                        NavigationStack {
                            LibraryView(account: account, folder: account.url, title: "TranferIt", share: nil)
                        }
                        .tabItem { Label("Thư mục", systemImage: "folder") }

                        NavigationStack { TransferView(accounts: model.accounts) }
                            .tabItem { Label("Truyền tệp", systemImage: "arrow.up.arrow.down") }

                        NavigationStack { SyncView(model: model, account: account) }
                            .tabItem { Label("Đồng bộ", systemImage: "arrow.triangle.2.circlepath") }

                        NavigationStack { PreferencesView(model: model, account: account) }
                            .tabItem { Label("Cài đặt", systemImage: "gearshape") }
                    }
                    .id(account.id)
                } else {
                    NavigationStack { LoginView(model: model) }
                }
            }
            .environmentObject(model)
            .environment(\.locale, Locale(identifier: language))
            .preferredColorScheme(theme == "light" ? .light : theme == "dark" ? .dark : nil)
            .tint(Color(red: 0.04, green: 0.42, blue: 0.39))
            .onChange(of: phase) {
                if $0 == .background { model.lockIfEnabled(); model.schedule() }
                if $0 == .active { model.resumeAfterPreview() }
            }
            .task(id: model.automaticTask(when: phase)) {
                guard model.automaticTask(when: phase) != nil else { return }
                while !Task.isCancelled {
                    await model.sync(folders: model.settings.automatic, camera: model.settings.cameraAuto == true)
                    do { try await Task.sleep(nanoseconds: 60_000_000_000) }
                    catch { return }
                }
            }
        }
        .backgroundTask(.appRefresh(Self.refreshID)) { await model.runBackground() }
    }
}

@MainActor
final class AppModel: ObservableObject {
    @Published private(set) var accounts: [Account]
    @Published private(set) var account: Account?
    @Published var settings = SyncSettings()
    @Published var status = ""
    @Published var error = ""
    @Published private(set) var syncing = false
    @Published private(set) var biometricEnabled = UserDefaults.standard.bool(forKey: "biometricLock")
    @Published private(set) var locked = false
    private var authenticating = false
    private var job: Task<[String], Never>?
    private var jobID: UUID?
    private var currentRequest: SyncRequest?
    @Published private var deferredRequest: SyncRequest?
    private var yieldedJob: UUID?
    private var previews = Set<UUID>()

    private struct SyncRequest {
        let accountID: String
        let settings: SyncSettings
        let folders: Bool
        let camera: Bool
    }
    @Published var progressLabel = ""
    @Published var completed = 0
    @Published var total: Int?

    struct AutomaticTask: Equatable {
        let accountID: String
        let settings: SyncSettings
    }

    init() {
        accounts = AccountStore.load()
        let id = UserDefaults.standard.string(forKey: "activeHost")
        account = accounts.first { $0.id == id } ?? accounts.first
        if let account { settings = .load(account) }
        locked = biometricEnabled && account != nil
        try? FolderSync.prepareInbox()
    }

    func automaticTask(when phase: ScenePhase) -> AutomaticTask? {
        guard phase == .active, !locked, let account, !settings.share.isEmpty,
              settings.automatic || settings.cameraAuto == true else { return nil }
        return AutomaticTask(accountID: account.id, settings: settings)
    }

    func connect(_ next: Account, replacing previous: Account? = nil) async throws {
        _ = try await DAV(next).list(next.url)
        if let previous, previous.id != next.id, accounts.contains(where: { $0.id == next.id }) {
            throw failure(tr("Máy chủ và tên đăng nhập này đã có trong danh sách."))
        }
        let shouldActivate = previous == nil || previous?.id == account?.id
        if shouldActivate { await stopSync() }
        var updated = accounts
        if let index = updated.firstIndex(where: { $0.id == (previous?.id ?? next.id) }) {
            updated[index] = next
        } else {
            updated.append(next)
        }
        try AccountStore.save(updated)
        accounts = updated
        if shouldActivate { switchTo(next) }
    }

    func switchTo(_ next: Account?) {
        guard !syncing else { return }
        deferredRequest = nil
        account = next
        settings = next.map(SyncSettings.load) ?? .init()
        UserDefaults.standard.set(next?.id, forKey: "activeHost")
        status = ""
        error = ""
        schedule()
    }

    func remove(_ removed: Account) {
        guard !syncing else { return }
        do {
            let remaining = accounts.filter { $0.id != removed.id }
            try AccountStore.save(remaining)
            accounts = remaining
            if account?.id == removed.id { switchTo(remaining.first) }
        } catch { self.error = error.localizedDescription }
    }

    func updateSettings() {
        if let account { settings.save(account) }
        schedule()
    }

    func schedule() {
        let identifier = TranferItApp.refreshID
        BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: identifier)
        let backgroundCamera = settings.cameraAuto == true && settings.cameraBackground == true
        guard account != nil, !settings.share.isEmpty, settings.automatic || backgroundCamera else { return }
        let request = BGAppRefreshTaskRequest(identifier: identifier)
        request.earliestBeginDate = Date(timeIntervalSinceNow: 15 * 60)
        try? BGTaskScheduler.shared.submit(request)
    }

    func runBackground() async {
        schedule()
        await sync(folders: settings.automatic,
                   camera: settings.cameraAuto == true && settings.cameraBackground == true, background: true)
    }

    func isSyncRequested(camera: Bool) -> Bool {
        guard let request = currentRequest ?? deferredRequest else { return false }
        return camera ? request.camera : request.folders
    }

    func stopSync() async {
        let hadDeferred = deferredRequest != nil
        deferredRequest = nil
        yieldedJob = nil
        guard let running = job, let id = jobID else {
            if hadDeferred { status = tr("Đã dừng đồng bộ.") }
            return
        }
        running.cancel()
        _ = await running.value
        if jobID == id { finishSync(id); status = tr("Đã dừng đồng bộ.") }
    }

    func prioritizePreview(_ id: UUID) {
        guard previews.insert(id).inserted, previews.count == 1,
              let job, let jobID, let currentRequest else { return }
        deferredRequest = currentRequest
        yieldedJob = jobID
        status = tr("Tạm dừng đồng bộ để ưu tiên tải tệp.")
        job.cancel()
    }

    func finishPreview(_ id: UUID) {
        if previews.remove(id) != nil { resumeAfterPreview() }
    }

    func resumeAfterPreview() {
        guard previews.isEmpty, !syncing, !locked, UIApplication.shared.applicationState == .active,
              let request = deferredRequest else { return }
        deferredRequest = nil
        guard request.accountID == account?.id, request.settings == settings else {
            status = ""
            return
        }
        Task {
            guard request.accountID == account?.id, request.settings == settings else { return }
            await sync(folders: request.folders, camera: request.camera)
        }
    }

    private func finishSync(_ id: UUID) {
        guard jobID == id else { return }
        jobID = nil
        job = nil
        yieldedJob = nil
        currentRequest = nil
        syncing = false
        resumeAfterPreview()
    }

    func sync(folders: Bool, camera: Bool, background: Bool = false) async {
        guard !syncing, let account, !settings.share.isEmpty, !Task.isCancelled, folders || camera else { return }
        let request = SyncRequest(accountID: account.id, settings: settings, folders: folders, camera: camera)
        guard previews.isEmpty else {
            if !background && deferredRequest == nil { deferredRequest = request }
            return
        }
        deferredRequest = nil
        currentRequest = request
        let selected = settings
        syncing = true
        status = ""
        progressLabel = tr("Đang chuẩn bị…")
        completed = 0
        total = nil
        let id = UUID()
        jobID = id
        defer { finishSync(id) }
        let progress: FolderSync.Progress = { [weak self] label, done, total in
            await self?.updateProgress(id, label, done, total)
        }
        let running = Task.detached(priority: .utility) {
            var messages: [String] = []
            if folders {
                do { messages.append(try await FolderSync.start(DAV(account), selected, progress: progress).summary) }
                catch { if !Task.isCancelled { messages.append(connectionMessage(error)) } }
            }
            if camera, !Task.isCancelled {
                do { messages.append(try await CameraUpload.run(account, selected, background: background, progress: progress).message) }
                catch { if !Task.isCancelled { messages.append(connectionMessage(error)) } }
            }
            return messages
        }
        job = running
        let messages = await withTaskCancellationHandler { await running.value } onCancel: { running.cancel() }
        guard jobID == id else { return }
        if running.isCancelled {
            if yieldedJob != id { status = tr("Đã dừng đồng bộ.") }
        }
        else if !messages.isEmpty { status = messages.joined(separator: "\n") }
    }

    private func updateProgress(_ id: UUID, _ label: String, _ done: Int, _ count: Int?) {
        guard jobID == id, yieldedJob != id else { return }
        progressLabel = label
        completed = done
        total = count
    }

    func lockIfEnabled() { if biometricEnabled && account != nil { locked = true } }

    func unlock() async {
        guard locked, !authenticating else { return }
        await authenticate {
            self.locked = false
        }
    }

    func toggleBiometric() async {
        await authenticate {
            self.biometricEnabled.toggle()
            UserDefaults.standard.set(self.biometricEnabled, forKey: "biometricLock")
        }
    }

    private func authenticate(_ completion: () -> Void) async {
        guard !authenticating else { return }
        authenticating = true
        defer { authenticating = false }
        let context = LAContext()
        do {
            if try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: tr("Bảo vệ tài khoản và tệp trong TranferIt.")) {
                error = ""
                completion()
            }
        } catch { self.error = error.localizedDescription }
    }
}

func connectionMessage(_ error: Error) -> String {
    let problem = error as NSError
    guard problem.domain == NSURLErrorDomain else { return error.localizedDescription }
    switch problem.code {
    case NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasUnknownRoot,
         NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateNotYetValid,
         NSURLErrorSecureConnectionFailed:
        return tr("Không xác minh được HTTPS. Hãy kiểm tra IP trong tab Kết nối, rồi dùng nút Cài đặt cert để xác minh CA của máy chủ.")
    case NSURLErrorCannotConnectToHost, NSURLErrorNotConnectedToInternet, NSURLErrorTimedOut:
        return tr("Không kết nối được máy chủ. Kiểm tra iPhone cùng Wi-Fi, quyền Mạng cục bộ của TranferIt và cổng máy chủ.")
    default: return error.localizedDescription
    }
}

struct LoginView: View {
    @ObservedObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let editing: Account?
    @State private var address: String
    @State private var user: String
    @State private var password: String
    @State private var showPassword = false

    init(model: AppModel, editing: Account? = nil) {
        self.model = model
        self.editing = editing
        _address = State(initialValue: editing?.url.absoluteString ?? "")
        _user = State(initialValue: editing?.user ?? "")
        _password = State(initialValue: editing?.password ?? "")
    }
    @State private var certificate: LocalCertificate?
    @State private var candidate: LocalCertificate?
    @State private var setupPort = ""
    @State private var loading = false
    @State private var message = ""

    var body: some View {
        Form {
            Section("Kết nối máy chủ") {
                TextField("https://192.168.1.10:8080", text: $address)
                    .accessibilityLabel("Địa chỉ máy chủ")
                    .keyboardType(.URL).textContentType(.URL).textInputAutocapitalization(.never).autocorrectionDisabled()
                TextField("Tên đăng nhập", text: $user)
                    .textContentType(.username).textInputAutocapitalization(.never).autocorrectionDisabled()
                HStack {
                    Group {
                        if showPassword {
                            TextField("Mật khẩu", text: $password)
                        } else {
                            SecureField("Mật khẩu", text: $password)
                        }
                    }
                    .textContentType(.password)
                    .textInputAutocapitalization(.never).autocorrectionDisabled()
                    Button { showPassword.toggle() } label: {
                        Image(systemName: showPassword ? "eye.slash" : "eye")
                            .frame(minWidth: 36, minHeight: 36)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(showPassword ? tr("Ẩn mật khẩu") : tr("Hiện mật khẩu"))
                }
                Button { Task { await connect() } } label: {
                    Label(editing == nil ? tr("Đăng nhập") : tr("Lưu"), systemImage: "arrow.right.circle")
                }
                    .disabled(loading || address.isEmpty || user.isEmpty || password.isEmpty)
            }
            Section("HTTPS nội bộ") {
                Button { Task { await fetchCertificate() } } label: { Label("Cài đặt cert", systemImage: "checkmark.shield") }
                    .disabled(loading || address.isEmpty)
                TextField("Cổng cài chứng chỉ (nếu cổng tự động lỗi)", text: $setupPort).keyboardType(.numberPad)
                if let certificate, certificate.host == (try? Account.endpoint(address)) {
                    Label("Đã xác minh CA của máy chủ này", systemImage: "checkmark.circle")
                }
            }
            if loading { ProgressView() }
            if !message.isEmpty { Text(message).foregroundStyle(.red) }
        }
        .tranferGlassPage()
        .navigationTitle(editing == nil ? tr("Thêm máy chủ") : tr("Sửa máy chủ"))
        .sheet(item: $candidate) { pending in
            NavigationStack {
                Form {
                    Section("Máy chủ") { Text(pending.host.absoluteString) }
                    Section("SHA-256") {
                        Text(pending.fingerprint).font(.system(.footnote, design: .monospaced)).textSelection(.enabled)
                        Text("Đối chiếu mã này với tab Kết nối trên máy tính trước khi cài. Chứng chỉ chỉ dùng trong TranferIt trên iPhone này.")
                            .font(.footnote)
                    }
                    Button("Mã khớp · Cài vào TranferIt") {
                        certificate = pending
                        candidate = nil
                        message = ""
                    }.buttonStyle(.borderedProminent)
                }
                .navigationTitle("Xác minh chứng chỉ")
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Hủy") { candidate = nil } } }
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func fetchCertificate() async {
        guard !loading else { return }
        loading = true
        defer { loading = false }
        do {
            let port = Int(setupPort)
            if !setupPort.isEmpty, port.map({ !(1...65535).contains($0) }) ?? true {
                throw failure(tr("Cổng cài chứng chỉ phải từ 1 đến 65535."))
            }
            candidate = try await LocalCertificate.download(from: Account.endpoint(address), setupPort: port)
            message = ""
        } catch { message = connectionMessage(error) }
    }

    private func connect() async {
        guard !loading else { return }
        loading = true
        defer { loading = false }
        do {
            guard !user.contains(":") else { throw failure(tr("Tên đăng nhập không được chứa dấu hai chấm.")) }
            let url = try Account.endpoint(address)
            let saved = model.accounts.first { $0.url == url && $0.user == user }?.certificate
            let existing = editing?.url == url ? editing?.certificate : saved
            let ca = certificate?.host == url ? certificate?.data : existing
            try await model.connect(Account(url: url, user: user, password: password, certificate: ca), replacing: editing)
            dismiss()
        } catch { message = connectionMessage(error) }
    }
}

struct SyncView: View {
    @State private var screenFlow: ScreenFlow?
    @State private var screenError: String?
    @ObservedObject var model: AppModel
    let account: Account
    @State private var shares: [String] = []
    @State private var message = ""
    @State private var sizes: [SyncArea: String] = [:]
    @State private var progressFrame: CGRect = .null
    @State private var progressOverlayReady = false

    var body: some View {
        ScrollViewReader { reader in
            syncForm
                .task(id: model.syncing) {
                    progressOverlayReady = false
                    if model.syncing {
                        // A lazy Form may not have created the progress row yet.
                        do {
                            try await Task.sleep(nanoseconds: 200_000_000)
                            progressOverlayReady = true
                        } catch {}
                    }
                }
                .overlay(alignment: .bottomTrailing) {
                    GeometryReader { viewport in
                        if model.syncing && progressOverlayReady &&
                            (progressFrame.isNull || progressFrame.maxY <= viewport.frame(in: .global).minY) {
                            Button {
                                withAnimation(.easeInOut(duration: 0.25)) { reader.scrollTo("sync-progress", anchor: .top) }
                            } label: {
                                floatingProgress
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel("Hiện tiến trình đồng bộ")
                            .padding(.trailing, 20)
                            .padding(.bottom, 12)
                            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomTrailing)
                        }
                    }
                }
        }
        .navigationTitle("Đồng bộ")
        .toolbar {
            Button {
                Task {
                    if await screenCameraPermission() { screenFlow = ScreenFlow() }
                    else { screenError = tr("Cho phép TranferIt dùng Camera trong Cài đặt iPhone để quét mã QR.") }
                }
            } label: { Label("Màn hình phụ", systemImage: "rectangle.connected.to.line.below") }
        }
        .fullScreenCover(item: $screenFlow) { _ in ScreenFlowView(accounts: model.accounts) }
        .alert("Màn hình phụ", isPresented: Binding(get: { screenError != nil }, set: { if !$0 { screenError = nil } })) {
            Button("OK", role: .cancel) { screenError = nil }
        } message: { Text(screenError ?? "") }
        .refreshable { await load() }
        .task { await load() }
        .onChange(of: model.settings) { _ in model.updateSettings() }
        .onChange(of: model.settings.share) { _ in sizes = [:] }
        .onChange(of: model.settings.cameraAuto) { if $0 == true { Task { await requestPhotos() } } }
    }

    private var syncForm: some View {
        Form {
            if model.syncing || !message.isEmpty || !model.status.isEmpty {
                Section {
                    if model.syncing {
                        VStack(alignment: .leading, spacing: 12) {
                            if let total = model.total {
                                ProgressView(value: Double(model.completed), total: Double(max(total, 1))) {
                                    Text("\(model.completed)/\(total) tệp")
                                } currentValueLabel: { Text(model.progressLabel).lineLimit(1) }
                            } else { ProgressView(model.progressLabel) }
                            Button("Dừng", role: .cancel) { Task { await model.stopSync() } }
                        }
                        .background {
                            GeometryReader { geometry in
                                let frame = geometry.frame(in: .global)
                                Color.clear
                                    .onAppear { progressFrame = frame }
                                    .onChange(of: frame) { progressFrame = $0 }
                                    .onDisappear { progressFrame = .null }
                            }
                        }
                        .id("sync-progress")
                    }
                    if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
                    if !model.status.isEmpty, !model.syncing { Text(model.status).foregroundStyle(.secondary) }
                }
            }
            Section("Đồng bộ thư viện và thư mục") {
                Picker("Thư mục Sync", selection: $model.settings.share) {
                    Text("Chọn thư mục Sync").tag("")
                    if !model.settings.share.isEmpty, !shares.contains(model.settings.share) {
                        Text(model.settings.share + tr(" (chưa tìm thấy)")).tag(model.settings.share)
                    }
                    ForEach(shares, id: \.self) { Text($0).tag($0) }
                }
                Toggle("Document", isOn: option(\.documents, true))
                Picker("Chiều đồng bộ", selection: $model.settings.direction) {
                    ForEach(SyncDirection.allCases) { Text($0.title).tag($0) }
                }
                Toggle("Tự động đồng bộ", isOn: $model.settings.automatic)
                syncButton(camera: false)
                if !model.settings.share.isEmpty {
                    Button("Tính dung lượng trên iPhone và máy chủ") { Task { await countSize() } }.disabled(!ready)
                    ForEach(SyncArea.allCases) { area in
                        if let size = sizes[area] { LabeledContent(area.rawValue, value: size) }
                    }
                }
            }
            Section {
                Toggle("Tự động tải ảnh", isOn: option(\.cameraAuto, false))
                Toggle("Tải cả video", isOn: option(\.cameraVideo, false))
                Toggle("Chỉ dùng Wi-Fi", isOn: option(\.cameraWiFi, true))
                Toggle("Cho phép tải khi chạy nền", isOn: option(\.cameraBackground, false))
                syncButton(camera: true)
            } header: {
                Text("Camera Upload")
            } footer: {
                Text("Ảnh và video được lưu vào Camera Upload, cùng cấp với Document. iOS quyết định thời gian chạy nền. TranferIt có thể tải bản gốc từ iCloud khi có kết nối phù hợp.")
            }
            if !model.settings.share.isEmpty {
                Section("Thư mục trên iPhone") {
                    let folder = FolderSync.localFolder(account, model.settings.share)
                    Text(tr("Tệp → Trên iPhone → TranferIt → ") + folder.pathComponents.dropFirst(FolderSync.documents.pathComponents.count).joined(separator: " → "))
                    Text("Đồng bộ giữ lại dữ liệu ở phía còn lại khi một tệp bị xóa. Tệp sửa khác nhau ở hai thiết bị sẽ được báo xung đột.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
        .tranferGlassPage()
    }

    private var floatingProgress: some View {
        let fraction = model.total.map { min(1, max(0, Double(model.completed) / Double(max($0, 1)))) }
        return ZStack {
            Circle().fill(.regularMaterial)
            Circle().strokeBorder(Color.accentColor.opacity(0.18), lineWidth: 5)
            if let fraction {
                Circle().trim(from: 0, to: fraction).stroke(.tint, style: StrokeStyle(lineWidth: 5, lineCap: .round))
                    .rotationEffect(.degrees(-90)).padding(2.5)
                Text(fraction, format: .percent.precision(.fractionLength(0)))
                    .font(.system(.footnote, design: .rounded).bold()).monospacedDigit()
            } else {
                ProgressView().controlSize(.small)
            }
        }
        .frame(width: 58, height: 58)
        .shadow(color: .black.opacity(0.2), radius: 12, y: 4)
    }

    @ViewBuilder
    private func syncButton(camera: Bool) -> some View {
        if model.isSyncRequested(camera: camera) {
            Button("Dừng", role: .cancel) { Task { await model.stopSync() } }
        } else {
            Button("Đồng bộ ngay") {
                Task {
                    if camera { await requestPhotos() }
                    await model.sync(folders: !camera, camera: camera)
                }
            }
            .disabled(!ready || model.syncing)
        }
    }

    private var ready: Bool { shares.contains(model.settings.share) }

    private func option(_ field: WritableKeyPath<SyncSettings, Bool?>, _ fallback: Bool) -> Binding<Bool> {
        Binding { model.settings[keyPath: field] ?? fallback }
        set: { model.settings[keyPath: field] = $0 }
    }

    private func requestPhotos() async {
        let result = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        if result != .authorized && result != .limited {
            message = tr("Hãy cho TranferIt quyền truy cập ảnh trong Cài đặt iPhone.")
        }
    }

    private func load() async {
        do {
            shares = try await DAV(account).syncShares()
            message = shares.isEmpty ? "Hãy chia sẻ một thư mục loại Sync trên máy chủ đang đăng nhập." : ""
        } catch { message = connectionMessage(error) }
    }

    private func countSize() async {
        let selected = model.settings.share
        message = tr("Đang tính dung lượng…")
        do {
            let client = DAV(account)
            for area in SyncArea.allCases {
                let local = FolderSync.localFolder(account, selected)
                let localSize = await Task.detached { StorageTools.size(of: local) }.value
                let remote = account.url.appendingPathComponent(selected, isDirectory: true)
                    .appendingPathComponent(area.rawValue, isDirectory: true)
                let remoteSize = try await client.directorySize(remote)
                guard model.settings.share == selected else { return }
                sizes[area] = "iPhone \(StorageTools.display(localSize)) · PC \(StorageTools.display(remoteSize))"
            }
            message = ""
        } catch { message = connectionMessage(error) }
    }
}

struct PreferencesView: View {
    @ObservedObject var model: AppModel
    let account: Account
    @State private var adding = false
    @State private var editing: Account?
    @AppStorage("showHidden") private var showHidden = true
    @State private var switching: Account?
    @AppStorage("theme") private var theme = "system"
    @AppStorage("language") private var language = "vi"
    @State private var deleting: Account?
    @State private var clearCache = false
    @State private var cacheBytes: Int64 = 0
    @State private var message = ""

    var body: some View {
        Form {
            Section("Máy chủ đã lưu") {
                ForEach(model.accounts) { saved in
                    Button {
                        guard saved.id != account.id else { return }
                        if model.syncing { switching = saved } else { model.switchTo(saved) }
                    } label: {
                        HStack {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(saved.url.absoluteString)
                                Text(saved.user).font(.footnote).foregroundStyle(.secondary)
                            }
                            Spacer()
                            if saved.id == account.id { Image(systemName: "checkmark.circle.fill") }
                        }
                    }
                    .swipeActions(allowsFullSwipe: false) {
                        Button("Xóa", role: .destructive) { deleting = saved }.disabled(model.syncing)
                        Button { editing = saved } label: { Label("Sửa", systemImage: "pencil") }
                            .tint(.blue).disabled(model.syncing && saved.id == account.id)
                    }
                }
                Button { adding = true } label: { Label("Thêm máy chủ", systemImage: "plus") }
            }
            Section("Giao diện") {
                Picker("Theme", selection: $theme) {
                    Text("Hệ thống").tag("system")
                    Text("Sáng").tag("light")
                    Text("Tối").tag("dark")
                }
                Picker("Ngôn ngữ", selection: $language) {
                    Text(verbatim: "Tiếng Việt").tag("vi")
                    Text(verbatim: "English").tag("en")
                }
                Toggle("Hiện thư mục ẩn", isOn: $showHidden)
            }
            Section("Bảo mật") {
                Button {
                    Task { await model.toggleBiometric() }
                } label: {
                    LabeledContent("Khóa bằng Touch ID hoặc Face ID", value: model.biometricEnabled ? "Bật" : "Tắt")
                }
                if !model.error.isEmpty { Text(model.error).foregroundStyle(.secondary) }
            }
            Section("Bộ nhớ đệm") {
                LabeledContent("Dung lượng cache", value: StorageTools.display(cacheBytes))
                Button("Xóa bộ nhớ đệm", role: .destructive) { clearCache = true }
                if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
            }
            Section("Thông tin") {
                LabeledContent("Phiên bản", value: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "—")
                LabeledContent("Tác giả", value: "BS. Nguyễn Văn Phê")
            }
        }
        .tranferGlassPage()
        .navigationTitle("Cài đặt")
        .alert("Dừng đồng bộ và chuyển tài khoản?",
               isPresented: Binding(get: { switching != nil }, set: { if !$0 { switching = nil } }),
               presenting: switching) { next in
            Button("Dừng và chuyển") { Task { await model.stopSync(); model.switchTo(next) } }
            Button("Hủy", role: .cancel) {}
        }
        .task { await refreshCache() }
        .sheet(isPresented: $adding) { NavigationStack { LoginView(model: model) } }
        .sheet(item: $editing) { saved in NavigationStack { LoginView(model: model, editing: saved) } }
        .confirmationDialog("Xóa máy chủ đã lưu?",
                            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            presenting: deleting) { saved in
            Button("Xóa tài khoản", role: .destructive) { model.remove(saved) }
        } message: { saved in
            Text(saved.url.absoluteString + tr(". Các tệp đã đồng bộ trên iPhone vẫn được giữ."))
        }
        .confirmationDialog("Xóa các bản xem trước và bản tải tạm?", isPresented: $clearCache) {
            Button("Xóa cache", role: .destructive) {
                do { try StorageTools.clearCache(); Task { await refreshCache() } }
                catch { message = error.localizedDescription }
            }
        }
    }

    private func refreshCache() async {
        cacheBytes = await Task.detached { StorageTools.size(of: StorageTools.cache) }.value
    }
}

private enum LibraryOrder: String {
    case name, modified, size
}

struct LibraryView: View {
    @EnvironmentObject private var model: AppModel
    let account: Account
    let folder: URL
    let title: String
    let share: SharedFolder?
    @State private var items: [DAVEntry] = []
    @State private var folders: [SharedFolder] = []
    @State private var query = ""
    @AppStorage("showHidden") private var showHidden = true
    @AppStorage("libraryIconGrid") private var iconGrid = false
    @AppStorage("libraryOrder") private var sortOrder = LibraryOrder.name
    @AppStorage("libraryAscending") private var ascending = true
    @State private var creatingFolder = false
    @State private var folderName = ""
    @State private var size: Int64?
    @State private var message = ""
    @State private var busy = false
    @State private var uploading = false
    @State private var replacing: DAVEntry?
    @State private var preview: URL?
    @State private var exporting: ExportedFile?
    @State private var deleting: DAVEntry?
    @State private var moving: DAVEntry?
    @State private var renaming: DAVEntry?
    @State private var newName = ""
    @State private var downloading: DAVEntry?
    @State private var downloadTask: Task<Void, Never>?
    @State private var downloadID: UUID?
    @State private var downloadMeter: NetworkMeter?

    private struct ExportedFile: Identifiable {
        var id: URL { url }
        let url: URL
    }

    private var browsableItems: [DAVEntry] { showHidden ? items : items.filter { !$0.name.hasPrefix(".") } }

    private var visibleItems: [DAVEntry] {
        let term = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let matched = term.isEmpty ? browsableItems : browsableItems.filter { $0.name.localizedStandardContains(term) }
        return matched.sorted { left, right in
            if left.directory != right.directory { return left.directory }
            switch sortOrder {
            case .name:
                let comparison = left.name.localizedStandardCompare(right.name)
                if comparison != .orderedSame { return ascending ? comparison == .orderedAscending : comparison == .orderedDescending }
            case .modified:
                if left.modified != right.modified { return order(left.modified, right.modified) }
            case .size:
                if !left.directory, left.size != right.size { return order(left.size, right.size) }
            }
            let tie = left.name.localizedStandardCompare(right.name)
            return tie == .orderedSame ? left.name < right.name : tie == .orderedAscending
        }
    }

    private func order<Value: Comparable>(_ left: Value?, _ right: Value?) -> Bool {
        guard let left else { return false }
        guard let right else { return true }
        return ascending ? left < right : left > right
    }

    var body: some View {
        Group {
            if iconGrid { grid } else { list }
        }
        .tranferGlassPage()
        .navigationTitle(title)
        .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Tìm trong thư mục")
        .refreshable { await load(); await loadSize() }
        .task { await load(); await loadSize() }
        .toolbar {
            ToolbarItemGroup(placement: .navigationBarTrailing) {
                if share?.writable == true {
                    Button {
                        folderName = ""
                        creatingFolder = true
                    } label: { Label("Thêm thư mục", systemImage: "folder.badge.plus") }
                        .disabled(busy)
                    Button {
                        replacing = nil
                        uploading = true
                    } label: { Label("Thêm tệp", systemImage: "doc.badge.plus") }
                        .disabled(busy)
                }
                displayMenu
            }
        }
        .alert("Thêm thư mục", isPresented: $creatingFolder) {
            TextField("Tên thư mục", text: $folderName)
            Button("Tạo") {
                let name = folderName
                Task { await createFolder(name) }
            }
            .disabled(folderName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            Button("Hủy", role: .cancel) {}
        }
        .fileImporter(isPresented: $uploading, allowedContentTypes: [.data]) { result in
            Task { await upload(result) }
        }
        .quickLookPreview($preview)
        .sheet(item: $exporting) { file in FileActivity(url: file.url) }
        .sheet(item: $moving) { item in
            if let share {
                let root = account.url.appendingPathComponent(share.name, isDirectory: true)
                NavigationStack {
                    MoveDestination(account: account, source: item, folder: root) { destination in
                        moving = nil
                        let target = destination.appendingPathComponent(item.name, isDirectory: item.directory)
                        Task { await move(item, to: target) }
                    }
                }
            }
        }
        .confirmationDialog("Xóa khỏi máy chủ?",
                            isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }),
                            presenting: deleting) { item in
            Button("Xóa", role: .destructive) { Task { await remove(item) } }
        } message: { item in
            Text(item.name + (item.directory ? " và toàn bộ nội dung bên trong sẽ bị xóa trên máy chủ." : " sẽ bị xóa trên máy chủ."))
        }
        .onDisappear { if downloading != nil { cancelDownload() } }
        .overlay {
            if let downloading { downloadPanel(downloading) }
            if let renaming { renamePanel(renaming) }
        }
    }

    private var list: some View {
        List {
            Section {
                libraryStatus
                ForEach(visibleItems) { item in row(item) }
            } footer: { Text(folderSummary) }
        }
    }

    private var grid: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                libraryStatus
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 105), spacing: 10)], spacing: 10) {
                    ForEach(visibleItems) { item in tile(item) }
                }
                Text(folderSummary).font(.footnote).foregroundStyle(.secondary)
            }
            .padding(16)
        }
    }

    @ViewBuilder
    private var libraryStatus: some View {
        if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
        if busy { ProgressView() }
    }

    private var folderSummary: String {
        let directories = browsableItems.filter(\.directory).count
        let summary = String(format: tr("%d tệp · %d thư mục"), browsableItems.count - directories, directories)
        return summary + (size.map { " · " + StorageTools.display($0) } ?? tr(" · đang tính dung lượng…"))
    }

    private var displayMenu: some View {
        Menu {
            Picker("Kiểu hiển thị", selection: $iconGrid) {
                Label("Danh sách", systemImage: "list.bullet").tag(false)
                Label("Biểu tượng", systemImage: "square.grid.2x2").tag(true)
            }
            Picker("Sắp xếp theo", selection: $sortOrder) {
                Text("Tên").tag(LibraryOrder.name)
                Text("Ngày sửa đổi").tag(LibraryOrder.modified)
                Text("Dung lượng").tag(LibraryOrder.size)
            }
            Picker("Thứ tự", selection: $ascending) {
                Text("Tăng dần").tag(true)
                Text("Giảm dần").tag(false)
            }
        } label: {
            Label("Tùy chọn hiển thị", systemImage: "line.3.horizontal.decrease.circle")
        }
    }

    private func destination(_ item: DAVEntry) -> LibraryView {
        LibraryView(account: account, folder: item.url, title: item.name,
                    share: share ?? folders.first { $0.name == item.name })
    }

    private func tile(_ item: DAVEntry) -> some View {
        Group {
            if item.directory {
                NavigationLink { destination(item) } label: { tileLabel(item) }
            } else {
                Button { open(item, externally: false) } label: { tileLabel(item) }.disabled(busy)
            }
        }
        .buttonStyle(.plain)
        .overlay(alignment: .topTrailing) {
            if !item.directory || canChange(item) {
                entryMenu(item, symbol: "ellipsis")
            }
        }
    }

    private func tileLabel(_ item: DAVEntry) -> some View {
        VStack(spacing: 5) {
            Image(systemName: item.directory ? "folder.fill" : "doc.fill")
                .font(.system(size: 33))
                .foregroundStyle(item.directory ? Color.accentColor : Color.secondary)
            Text(item.name).font(.footnote)
                .lineLimit(2).multilineTextAlignment(.center)
            metadata(item)
        }
        .padding(.horizontal, 6)
        .padding(.top, 12)
        .frame(maxWidth: .infinity, minHeight: 130)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
        .contentShape(Rectangle())
    }

    private func metadata(_ item: DAVEntry) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 5) {
                if !item.directory, let size = item.size { Text(StorageTools.display(size)) }
                if let modified = item.modified { Text(modified, format: .dateTime.day().month().year()) }
            }
            if let modified = item.modified, sortOrder == .modified {
                Text(modified, format: .dateTime.day().month().year())
            } else if !item.directory, let size = item.size {
                Text(StorageTools.display(size))
            }
        }
        .font(.caption2)
        .foregroundStyle(.secondary)
        .lineLimit(1)
    }

    private func downloadPanel(_ item: DAVEntry) -> some View {
        GlassPopup(symbol: "doc.fill", title: "Đang tải tệp") {
            Text(item.name).font(.subheadline).multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let meter = downloadMeter {
                if meter.total > 0 {
                    HStack {
                        ProgressView(value: meter.fraction)
                        Text(meter.fraction, format: .percent.precision(.fractionLength(0)))
                    }.monospacedDigit()
                } else { ProgressView() }
                if meter.bytes == 0 {
                    Text("Đang chờ dữ liệu…").font(.footnote).foregroundStyle(.secondary)
                } else {
                    Text(meter.detail).font(.footnote).monospacedDigit().foregroundStyle(.secondary)
                }
                if let eta = meter.remaining { Text(eta).font(.footnote).foregroundStyle(.secondary) }
            }
            Button("Hủy tải", role: .cancel) { cancelDownload() }
                .buttonStyle(.bordered)
        }
    }

    private func renamePanel(_ item: DAVEntry) -> some View {
        GlassPopup(symbol: item.directory ? "folder" : "doc", title: "Đổi tên") {
            Text(item.name).font(.subheadline).foregroundStyle(.secondary)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
            TextField("Tên mới", text: $newName, axis: .vertical)
                .lineLimit(2...4)
                .padding(12).background(.thinMaterial, in: RoundedRectangle(cornerRadius: 12))
                .textInputAutocapitalization(.never).autocorrectionDisabled()
            HStack(spacing: 12) {
                Button("Hủy", role: .cancel) { renaming = nil }.buttonStyle(.bordered)
                Button("Lưu") {
                    let name = newName
                    renaming = nil
                    Task { await rename(item, to: name) }
                }.buttonStyle(.borderedProminent)
            }
        }
    }

    private func row(_ item: DAVEntry) -> some View {
        HStack(spacing: 8) {
            if item.directory {
                NavigationLink { destination(item) } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        Label(item.name, systemImage: "folder").lineLimit(1)
                        metadata(item)
                    }
                }
            } else {
                Button { open(item, externally: false) } label: {
                    VStack(alignment: .leading, spacing: 4) {
                        Label(item.name, systemImage: "doc").lineLimit(1)
                        metadata(item)
                    }
                }.buttonStyle(.plain).disabled(busy)
            }
            Spacer(minLength: 6)
            if !item.directory || canChange(item) {
                entryMenu(item, symbol: "ellipsis.circle")
            }
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if canChange(item) {
                Button(role: .destructive) { deleting = item } label: { Label("Xóa", systemImage: "trash") }
                if item.directory {
                    Button { moving = item } label: { Label("Di chuyển", systemImage: "folder") }.tint(.blue)
                    Button { promptRename(item) } label: { Label("Đổi tên", systemImage: "pencil") }.tint(.orange)
                } else {
                    Button { replace(item) } label: { Label("Sửa", systemImage: "pencil") }.tint(.orange)
                }
            }
            if !item.directory {
                Button { open(item, externally: true) } label: { Label("Tải", systemImage: "arrow.down") }.tint(.blue)
                Button { open(item, externally: false) } label: { Label("Xem", systemImage: "eye") }.tint(.teal)
            }
        }
    }

    private func entryMenu(_ item: DAVEntry, symbol: String) -> some View {
        Menu {
            if !item.directory {
                Section {
                    Button { open(item, externally: false) } label: { Label("Xem", systemImage: "eye") }
                    Button { open(item, externally: true) } label: {
                        Label("Tải xuống / Mở bằng…", systemImage: "arrow.down.to.line")
                    }
                }
            }
            if canChange(item) {
                Section {
                    Button { promptRename(item) } label: { Label("Đổi tên", systemImage: "pencil") }
                    Button { moving = item } label: { Label("Di chuyển", systemImage: "folder") }
                    if !item.directory {
                        Button { replace(item) } label: { Label("Thay bằng tệp đã sửa", systemImage: "square.and.arrow.up") }
                    }
                    Button(role: .destructive) { deleting = item } label: { Label("Xóa", systemImage: "trash") }
                }
            }
        } label: {
            Image(systemName: symbol)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.borderless)
        .accessibilityLabel(tr("Thao tác với") + " " + item.name)
        .disabled(busy)
    }

    private func canChange(_ item: DAVEntry) -> Bool {
        guard let share, share.writable else { return false }
        let shareRoot = account.url.appendingPathComponent(share.name, isDirectory: true)
        if share.kind == "sync" && folder == shareRoot && item.name.caseInsensitiveCompare("Document") == .orderedSame { return false }
        return true
    }

    private func load() async {
        do {
            let dav = DAV(account)
            items = try await dav.list(folder)
            if folder == account.url { folders = (try? await dav.sharedFolders()) ?? [] }
            message = items.isEmpty ? "Thư mục trống." : ""
        } catch {
            if !Task.isCancelled { message = connectionMessage(error) }
        }
    }

    private func loadSize() async {
        if folder == account.url {
            size = items.compactMap(\.size).reduce(0, +)
            return
        }
        do { size = try await DAV(account).directorySize(folder) }
        catch { if !Task.isCancelled { size = items.compactMap(\.size).reduce(0, +) } }
    }

    private func open(_ item: DAVEntry, externally: Bool) {
        guard !busy, downloading == nil else { return }
        let id = UUID()
        downloadID = id
        downloading = item
        downloadMeter = NetworkMeter(total: item.size ?? 0)
        let progress = TransferProgress { done, total in
            Task { @MainActor in
                guard downloadID == id, var meter = downloadMeter, done >= meter.bytes else { return }
                meter.bytes = done
                if total > 0 { meter.total = total }
                downloadMeter = meter
            }
        }
        downloadTask = Task {
            defer {
                model.finishPreview(id)
                if downloadID == id {
                    downloadID = nil
                    downloading = nil
                    downloadTask = nil
                    downloadMeter = nil
                }
            }
            do {
                let url = try await StorageTools.cachedFile(DAV(account), item, progress: progress) {
                    await model.prioritizePreview(id)
                }
                try Task.checkCancellation()
                if externally { exporting = ExportedFile(url: url) } else { preview = url }
                message = ""
            } catch {
                if !Task.isCancelled { message = connectionMessage(error) }
            }
        }
    }

    private func cancelDownload() {
        downloadTask?.cancel()
        downloadTask = nil
        downloadID = nil
        downloading = nil
        downloadMeter = nil
    }

    private func promptRename(_ item: DAVEntry) { newName = item.name; renaming = item }

    private func validName(_ raw: String) -> String? {
        let name = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !name.isEmpty, ![".", ".."].contains(name), !name.contains("/"), !name.contains("\\"),
              !name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) else { return nil }
        return name
    }

    private func rename(_ item: DAVEntry, to raw: String) async {
        guard let name = validName(raw) else {
            message = tr("Tên tệp không hợp lệ.")
            return
        }
        guard name != item.name else { return }
        await move(item, to: folder.appendingPathComponent(name, isDirectory: item.directory))
    }

    private func createFolder(_ raw: String) async {
        guard share?.writable == true, !busy else { return }
        guard let name = validName(raw) else {
            message = tr("Tên thư mục không hợp lệ.")
            return
        }
        guard !items.contains(where: { $0.name == name }) else {
            message = tr("Tên này đã được sử dụng trong thư mục.")
            return
        }
        busy = true
        defer { busy = false }
        do {
            try await DAV(account).makeFolder(folder.appendingPathComponent(name, isDirectory: true))
            await load()
            await loadSize()
        } catch { message = connectionMessage(error) }
    }

    private func replace(_ item: DAVEntry) { replacing = item; uploading = true }

    private func upload(_ result: Result<URL, Error>) async {
        guard share?.writable == true, !busy else { return }
        busy = true
        defer { busy = false; replacing = nil }
        do {
            let file = try result.get()
            let accessed = file.startAccessingSecurityScopedResource()
            defer { if accessed { file.stopAccessingSecurityScopedResource() } }
            let client = DAV(account)
            if let replacing {
                guard let tag = replacing.etag, tag.hasPrefix("\"") else {
                    throw failure(tr("Hãy làm mới thư mục để xác minh bản hiện tại trước khi thay tệp."))
                }
                _ = try await client.upload(file, to: replacing.url, etag: tag)
            } else {
                _ = try await client.upload(file, to: folder.appendingPathComponent(file.lastPathComponent))
            }
            await load()
            await loadSize()
        } catch { message = connectionMessage(error) }
    }

    private func remove(_ item: DAVEntry) async {
        guard canChange(item), !busy else { return }
        busy = true
        defer { busy = false }
        do { try await DAV(account).remove(item); await load(); await loadSize() }
        catch { message = connectionMessage(error) }
    }

    private func move(_ item: DAVEntry, to target: URL) async {
        guard canChange(item), !busy else { return }
        busy = true
        defer { busy = false }
        do { try await DAV(account).move(item, to: target); await load(); await loadSize() }
        catch { message = connectionMessage(error) }
    }
}

private struct MoveDestination: View {
    @AppStorage("showHidden") private var showHidden = true
    let account: Account
    let source: DAVEntry
    let folder: URL
    let finish: (URL) -> Void
    @State private var children: [DAVEntry] = []
    @State private var message = ""

    var body: some View {
        List {
            Button("Di chuyển vào đây") { finish(folder) }
                .disabled(folder.pathComponents == source.url.deletingLastPathComponent().pathComponents)
            if !message.isEmpty { Text(message).foregroundStyle(.secondary) }
            ForEach(children.filter { showHidden || !$0.name.hasPrefix(".") }) { entry in
                NavigationLink {
                    MoveDestination(account: account, source: source, folder: entry.url, finish: finish)
                } label: { Label(entry.name, systemImage: "folder") }
            }
        }
        .navigationTitle(folder.lastPathComponent)
        .task {
            do {
                children = try await DAV(account).list(folder).filter {
                    $0.directory && $0.url.pathComponents != source.url.pathComponents
                }
            } catch { message = connectionMessage(error) }
        }
    }
}

private struct FileActivity: UIViewControllerRepresentable {
    let url: URL
    func makeUIViewController(context: Context) -> UIActivityViewController {
        UIActivityViewController(activityItems: [url], applicationActivities: nil)
    }
    func updateUIViewController(_ controller: UIActivityViewController, context: Context) {}
}


extension View {
    func tranferGlassPage() -> some View {
        scrollContentBackground(.hidden)
            .background { TranferBackdrop() }
            .toolbarBackground(.ultraThinMaterial, for: .navigationBar, .tabBar)
    }
}

private struct TranferBackdrop: View {
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        ZStack {
            (scheme == .dark ? Color(red: 0.05, green: 0.09, blue: 0.13) : Color(red: 0.965, green: 0.977, blue: 0.988))
            RadialGradient(colors: [Color.teal.opacity(scheme == .dark ? 0.37 : 0.16), .clear],
                           center: .topTrailing, startRadius: 12, endRadius: 360)
            RadialGradient(colors: [Color.blue.opacity(scheme == .dark ? 0.25 : 0.11), .clear],
                           center: .bottomLeading, startRadius: 10, endRadius: 380)
        }.ignoresSafeArea()
    }
}

struct GlassSurface: View {
    var radius: CGFloat = 24
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        backdrop(shape)
        .overlay {
            shape.strokeBorder(
                LinearGradient(colors: [.white.opacity(0.76), .white.opacity(0.12)], startPoint: .topLeading, endPoint: .bottomTrailing),
                lineWidth: 1
            )
        }
        .shadow(color: .black.opacity(scheme == .dark ? 0.16 : 0.06), radius: 11, y: 5)
    }

    @ViewBuilder
    private func backdrop(_ shape: RoundedRectangle) -> some View {
#if compiler(>=6.2)
        if #available(iOS 26.0, *) {
            Color.clear.glassEffect(.regular, in: shape)
        } else {
            tintFallback(shape)
        }
#else
        tintFallback(shape)
#endif
    }

    private func tintFallback(_ shape: RoundedRectangle) -> some View {
        shape.fill(.thinMaterial)
            .overlay {
                shape.fill(LinearGradient(colors: [.white.opacity(scheme == .dark ? 0.14 : 0.48), .clear],
                                          startPoint: .topLeading, endPoint: .bottomTrailing))
            }
    }
}

private struct GlassPopup<Content: View>: View {
    let symbol: String
    let title: Text
    @ViewBuilder var content: Content

    init(symbol: String, title: LocalizedStringKey, @ViewBuilder content: () -> Content) {
        self.symbol = symbol
        self.title = Text(title)
        self.content = content()
    }

    init(symbol: String, title: Text, @ViewBuilder content: () -> Content) {
        self.symbol = symbol
        self.title = title
        self.content = content()
    }

    var body: some View {
        ZStack {
            Color.black.opacity(0.3).ignoresSafeArea()
            VStack(spacing: 15) {
                Image(systemName: symbol)
                    .font(.title2.weight(.semibold))
                    .foregroundStyle(.tint)
                    .frame(width: 52, height: 52)
                    .background(Color.accentColor.opacity(0.12), in: Circle())
                    .accessibilityHidden(true)
                title.font(.title3.bold()).lineLimit(2).multilineTextAlignment(.center).accessibilityAddTraits(.isHeader)
                content
            }
            .padding(23)
            .frame(maxWidth: 340)
            .background { GlassSurface() }
            .padding(.horizontal, 24)
            .accessibilityAddTraits(.isModal)
        }.frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
