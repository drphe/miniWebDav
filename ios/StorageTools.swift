import CryptoKit
import Foundation
import Network
import Photos

enum StorageTools {
    static var cache: URL {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("TranferItPreviews", isDirectory: true)
    }

    static func size(of folder: URL) -> Int64 {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey, .fileSizeKey]
        guard let entries = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: Array(keys)) else { return 0 }
        var total: Int64 = 0
        for case let entry as URL in entries {
            guard let values = try? entry.resourceValues(forKeys: keys) else { continue }
            if values.isSymbolicLink == true { entries.skipDescendants(); continue }
            if values.isRegularFile == true {
                total += Int64(values.fileSize ?? 0)
            }
        }
        return total
    }

    static func display(_ bytes: Int64) -> String { ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file) }

    static func cachedFile(_ dav: DAV, _ item: DAVEntry, progress: TransferProgress? = nil,
                           willDownload: @Sendable () async -> Void = {}) async throws -> URL {
        let identity = dav.account.id + item.url.absoluteString + (item.etag ?? UUID().uuidString)
        let key = SHA256.hash(data: Data(identity.utf8)).map { String(format: "%02x", $0) }.joined()
        let files = FileManager.default
        let directory = cache.appendingPathComponent(key, isDirectory: true)
        let destination = directory.appendingPathComponent(item.name)
        if files.fileExists(atPath: destination.path) { return destination }

        try Task.checkCancellation()
        await willDownload()
        try Task.checkCancellation()
        let temporary = try await dav.download(item.url, etag: item.etag.flatMap { $0.hasPrefix("W/") ? nil : $0 }, progress: progress)
        defer { try? files.removeItem(at: temporary) }
        try Task.checkCancellation()
        try files.createDirectory(at: directory, withIntermediateDirectories: true)
        do { try files.moveItem(at: temporary, to: destination) }
        catch { if !files.fileExists(atPath: destination.path) { throw error } }
        return destination
    }

    static func clearCache() throws {
        let files = FileManager.default
        if files.fileExists(atPath: cache.path) { try files.removeItem(at: cache) }
    }
}

enum CameraUpload {
    struct Report {
        var uploaded = 0
        var completed = 0
        var total = 0
        var firstFailure: String?

        var message: String {
            let summary = String(format: tr("Camera Upload: đã đồng bộ %d/%d mục, tải mới %d."),
                                 completed, total, uploaded)
            guard let firstFailure else { return summary }
            return summary + " " + String(format: tr("Mục chưa tải sẽ được thử lại. Lỗi: %@"), firstFailure)
        }
    }

    static func run(_ account: Account, _ settings: SyncSettings, background: Bool, progress: FolderSync.Progress) async throws -> Report {
        let wifiOnly = settings.cameraWiFi ?? true
        if wifiOnly, !(await onWiFi()) {
            throw failure(tr("Camera Upload đang đợi Wi-Fi."))
        }
        let authorization = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        guard authorization == .authorized || authorization == .limited else {
            throw failure(tr("Hãy cho TranferIt quyền đọc thư viện ảnh để dùng Camera Upload."))
        }

        let dav = DAV(account, wifiOnly: wifiOnly)
        guard try await dav.syncShares().contains(settings.share) else {
            throw failure(tr("Hãy chọn thư mục Sync khả dụng với máy chủ này."))
        }
        let media = dav.account.url.appendingPathComponent(settings.share, isDirectory: true)
        let name = "Camera Upload"
        let destination = media.appendingPathComponent(name, isDirectory: true)
        if !(try await dav.list(media)).contains(where: { $0.name == name && $0.directory }) {
            try await dav.makeFolder(destination)
        }
        var remoteNames = Set(try await dav.list(destination).map(\.name))
        let files = FileManager.default
        let state = files.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("CameraUpload", isDirectory: true).appendingPathComponent(account.id, isDirectory: true)
        try files.createDirectory(at: state, withIntermediateDirectories: true)
        let manifest = state.appendingPathComponent(settings.share + ".json")
        var sent = (try? Data(contentsOf: manifest)).flatMap { try? JSONDecoder().decode(Set<String>.self, from: $0) } ?? []

        let options = PHFetchOptions()
        options.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: false)]
        options.predicate = NSPredicate(format: "mediaType IN %@", settings.cameraVideo == true ?
            [PHAssetMediaType.image.rawValue, PHAssetMediaType.video.rawValue] : [PHAssetMediaType.image.rawValue])
        let assets = PHAsset.fetchAssets(with: options)
        var pending: [PHAsset] = []
        for index in 0..<assets.count {
            try Task.checkCancellation()
            let asset = assets.object(at: index)
            if !sent.contains(asset.localIdentifier) { pending.append(asset) }
        }
        var report = Report(completed: assets.count - pending.count, total: assets.count)
        await progress("Camera Upload", report.completed, report.total)
        if background {
            // Rotate the short background batch so unavailable assets cannot starve the rest.
            let cursor = manifest.appendingPathExtension("background")
            if let last = try? String(contentsOf: cursor, encoding: .utf8),
               let index = pending.firstIndex(where: { $0.localIdentifier == last }) {
                pending = Array(pending.dropFirst(index + 1)) + Array(pending.prefix(index + 1))
            }
            for asset in pending.prefix(8) {
                try Task.checkCancellation()
                try await process(asset)
                try asset.localIdentifier.write(to: cursor, atomically: true, encoding: .utf8)
            }
        } else {
            for asset in pending {
                try Task.checkCancellation()
                try await process(asset)
            }
        }

        func process(_ asset: PHAsset) async throws {
            if wifiOnly, !(await onWiFi()) { throw failure(tr("Camera Upload đang đợi Wi-Fi.")) }
            do {
                let choices = PHAssetResource.assetResources(for: asset)
                let resource = choices.first {
                    asset.mediaType == .image ? $0.type == .photo : $0.type == .video
                } ?? choices.first {
                    asset.mediaType == .image ? $0.type == .fullSizePhoto : $0.type == .fullSizeVideo
                }
                guard let resource else { throw failure(tr("Không đọc được bản gốc từ thư viện ảnh.")) }
                let source = URL(fileURLWithPath: resource.originalFilename)
                let fileName = safeName(source, id: asset.localIdentifier)
                if !remoteNames.contains(fileName) {
                    let local = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
                    defer { try? files.removeItem(at: local) }
                    // PhotoKit needs network access to export iCloud originals, even on Wi-Fi.
                    try await export(resource, to: local)
                    try Task.checkCancellation()
                    _ = try await dav.upload(local, to: destination.appendingPathComponent(fileName), timeout: 120)
                    remoteNames.insert(fileName)
                    report.uploaded += 1
                }
            } catch {
                try Task.checkCancellation()
                if report.firstFailure == nil { report.firstFailure = (error as NSError).localizedDescription }
                return
            }
            sent.insert(asset.localIdentifier)
            try JSONEncoder().encode(sent).write(to: manifest, options: .atomic)
            report.completed += 1
            await progress("Camera Upload", report.completed, report.total)
        }
        return report
    }

    private static func safeName(_ source: URL, id: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_"))
        let stem = source.deletingPathExtension().lastPathComponent.unicodeScalars
            .map { allowed.contains($0) ? String($0) : "_" }.joined()
        let ext = source.pathExtension.unicodeScalars.filter { allowed.contains($0) }.map(String.init).joined()
        let suffix = SHA256.hash(data: Data(id.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
        return "\(String(stem.prefix(60)))-\(suffix)" + (ext.isEmpty ? "" : "." + ext)
    }

    private static func export(_ resource: PHAssetResource, to url: URL) async throws {
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = true
        let export = try PhotoExport(url)
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                export.start(resource, options: options, continuation: continuation)
            }
        } onCancel: { export.cancel() }
    }

    private static func onWiFi() async -> Bool {
        await withCheckedContinuation { continuation in
            let monitor = NWPathMonitor(requiredInterfaceType: .wifi)
            monitor.pathUpdateHandler = { path in
                monitor.cancel()
                monitor.pathUpdateHandler = nil
                continuation.resume(returning: path.status == .satisfied)
            }
            monitor.start(queue: DispatchQueue(label: "app.tranferit.wifi"))
        }
    }
}

private final class PhotoExport: @unchecked Sendable {
    private let lock = NSLock()
    private let manager = PHAssetResourceManager.default()
    private var file: FileHandle?
    private var request: PHAssetResourceDataRequestID?
    private var continuation: CheckedContinuation<Void, Error>?
    private var result: Result<Void, Error>?

    init(_ url: URL) throws {
        guard FileManager.default.createFile(atPath: url.path, contents: nil) else {
            throw failure(tr("Không tạo được tệp ảnh tạm."))
        }
        file = try FileHandle(forWritingTo: url)
    }

    func start(_ resource: PHAssetResource, options: PHAssetResourceRequestOptions,
               continuation: CheckedContinuation<Void, Error>) {
        lock.lock()
        if let result {
            lock.unlock()
            continuation.resume(with: result)
            return
        }
        self.continuation = continuation
        lock.unlock()
        let id = manager.requestData(for: resource, options: options, dataReceivedHandler: { [self] in write($0) }) { [self] error in
            finish(error.map { .failure($0) } ?? .success(()), cancelRequest: false)
        }
        lock.lock()
        request = id
        let finished = result != nil
        lock.unlock()
        if finished { manager.cancelDataRequest(id) }
    }

    func cancel() { finish(.failure(CancellationError()), cancelRequest: true) }

    private func write(_ data: Data) {
        lock.lock()
        do { try file?.write(contentsOf: data); lock.unlock() }
        catch { lock.unlock(); finish(.failure(error), cancelRequest: true) }
    }

    private func finish(_ outcome: Result<Void, Error>, cancelRequest: Bool) {
        lock.lock()
        guard result == nil else { lock.unlock(); return }
        result = outcome
        let id = request
        let pending = continuation
        continuation = nil
        let output = file
        file = nil
        lock.unlock()
        try? output?.close()
        if cancelRequest, let id { manager.cancelDataRequest(id) }
        pending?.resume(with: outcome)
    }
}
