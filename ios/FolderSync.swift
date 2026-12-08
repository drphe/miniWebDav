import CryptoKit
import Darwin
import Foundation

enum SyncDirection: String, CaseIterable, Codable, Identifiable {
    case both, upload, download

    var id: Self { self }
    var title: String {
        switch self {
        case .both: return tr("Hai chiều")
        case .upload: return tr("iPhone → máy tính")
        case .download: return tr("Máy tính → iPhone")
        }
    }

    var sends: Bool { self != .download }
    var receives: Bool { self != .upload }
}

enum SyncArea: String, CaseIterable, Identifiable {
    case document = "Document"
    var id: String { rawValue }
}

struct SyncSettings: Codable, Equatable {
    var share = ""
    var direction: SyncDirection = .both
    var automatic = false
    var documents: Bool? = true
    var cameraAuto: Bool? = false
    var cameraVideo: Bool? = false
    var cameraWiFi: Bool? = true
    var cameraBackground: Bool? = false
    static func load(_ account: Account) -> Self {
        guard let data = UserDefaults.standard.data(forKey: "sync." + account.id) else { return .init() }
        return (try? JSONDecoder().decode(Self.self, from: data)) ?? .init()
    }

    func save(_ account: Account) {
        if let data = try? JSONEncoder().encode(self) {
            UserDefaults.standard.set(data, forKey: "sync." + account.id)
        }
    }
}

struct SyncResult {
    var uploaded = 0
    var downloaded = 0
    var skipped = 0
    var conflicts: [String] = []

    var summary: String {
        var message = String(format: tr("Đã gửi %d, đã nhận %d, bỏ qua %d tệp đã đồng bộ."), uploaded, downloaded, skipped)
        if !conflicts.isEmpty {
            message += String(format: tr(" Giữ nguyên %d mục xung đột: "), conflicts.count) + conflicts.prefix(3).joined(separator: ", ") + "."
        }
        return message
    }
}

enum FolderSync {
    private struct FileStamp: Codable, Equatable {
        let device: Int32
        let inode: UInt64
        let size: Int64
        let modified: Int
        let modifiedNanos: Int
        let changed: Int
        let changedNanos: Int

        static func read(_ url: URL) throws -> Self {
            var info = stat()
            let status = url.withUnsafeFileSystemRepresentation { path in path.map { lstat($0, &info) } ?? -1 }
            guard status == 0, (UInt32(info.st_mode) & UInt32(S_IFMT)) == UInt32(S_IFREG) else {
                throw failure(tr("Không đọc được tệp đồng bộ: ") + url.lastPathComponent)
            }
            return Self(device: info.st_dev, inode: info.st_ino, size: info.st_size,
                        modified: info.st_mtimespec.tv_sec, modifiedNanos: info.st_mtimespec.tv_nsec,
                        changed: info.st_ctimespec.tv_sec, changedNanos: info.st_ctimespec.tv_nsec)
        }
    }

    private struct Version: Codable, Equatable {
        let digest: String
        let etag: String
        var local: FileStamp?
    }

    // Keep the previous snapshot format and journal each successful comparison or transfer.
    private final class Ledger {
        private struct Record: Codable {
            let path: String
            let version: Version?
        }

        private(set) var versions: [String: Version]
        private let snapshot: URL
        private let journal: FileHandle

        init(_ snapshot: URL) throws {
            self.snapshot = snapshot
            let path = snapshot.appendingPathExtension("journal")
            let files = FileManager.default
            if !files.fileExists(atPath: path.path),
               !files.createFile(atPath: path.path, contents: nil) {
                throw failure(tr("Không tạo được nhật ký đồng bộ."))
            }
            versions = (try? Data(contentsOf: snapshot)).flatMap {
                try? JSONDecoder().decode([String: Version].self, from: $0)
            } ?? [:]
            let data = try Data(contentsOf: path)
            let complete = data.lastIndex(of: 10).map { $0 + 1 } ?? 0
            for line in data.prefix(complete).split(separator: 10) {
                let record = try JSONDecoder().decode(Record.self, from: Data(line))
                versions[record.path] = record.version
            }
            journal = try FileHandle(forWritingTo: path)
            try journal.truncate(atOffset: UInt64(complete))
            try journal.seek(toOffset: UInt64(complete))
        }

        deinit { try? journal.close() }

        func record(_ path: String, _ version: Version?) throws {
            guard versions[path] != version else { return }
            var line = try JSONEncoder().encode(Record(path: path, version: version))
            line.append(10)
            try journal.write(contentsOf: line)
            try journal.synchronize()
            versions[path] = version
        }

        func compact() throws {
            try JSONEncoder().encode(versions).write(to: snapshot, options: .atomic)
            try journal.truncate(atOffset: 0)
        }
    }

    private struct LocalEntry {
        let url: URL
        let directory: Bool
    }

    static let documents = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
    static let inbox = documents.appendingPathComponent("Document", isDirectory: true)
    private static let inboxOwner = "syncInboxOwner"

    static func prepareInbox() throws {
        let files = FileManager.default
        try files.createDirectory(at: documents, withIntermediateDirectories: true)
        reveal(documents)
        defer { reveal(inbox) }
        let legacy = documents.appendingPathComponent("TranferIt", isDirectory: true)
        let keys: Set<URLResourceKey> = [.isDirectoryKey, .isSymbolicLinkKey]
        let info = try? legacy.resourceValues(forKeys: keys)
        if info?.isDirectory == true && info?.isSymbolicLink != true {
            if !files.fileExists(atPath: inbox.path) {
                try files.moveItem(at: legacy, to: inbox)
                return
            }
            try localDirectory(inbox)
            let entries = try files.contentsOfDirectory(at: legacy, includingPropertiesForKeys: nil)
            let existing = try files.contentsOfDirectory(atPath: inbox.path)
            let names = Set(existing.map { $0.precomposedStringWithCanonicalMapping.lowercased() })
            for item in entries where !names.contains(item.lastPathComponent.precomposedStringWithCanonicalMapping.lowercased()) {
                let target = inbox.appendingPathComponent(item.lastPathComponent)
                try files.moveItem(at: item, to: target)
            }
            if try files.contentsOfDirectory(atPath: legacy.path).isEmpty { try files.removeItem(at: legacy) }
        }
        try localDirectory(inbox)
    }

    private static func reveal(_ directory: URL) {
        var directory = directory
        var values = URLResourceValues()
        values.isHidden = false
        try? directory.setResourceValues(values)
    }

    static func localFolder(_ account: Account, _ share: String) -> URL {
        let key = account.id + "/" + share
        let owner = UserDefaults.standard.string(forKey: inboxOwner)
        if owner == nil || owner == key { return inbox }
        return documents.appendingPathComponent("Sync-" + String(account.id.prefix(8)), isDirectory: true)
            .appendingPathComponent(share, isDirectory: true)
            .appendingPathComponent("Document", isDirectory: true)
    }

    typealias Progress = @Sendable (String, Int, Int?) async -> Void

    static func start(_ dav: DAV, _ settings: SyncSettings, progress: Progress) async throws -> SyncResult {
        let name = settings.share
        await progress(tr("Đang quét thư mục Document…"), 0, nil)
        guard !name.isEmpty, try await dav.syncShares().contains(name) else {
            throw failure(tr("Thư mục Sync chưa khả dụng với địa chỉ máy chủ này."))
        }
        guard settings.documents ?? true else { return SyncResult() }
        let files = FileManager.default
        let remoteRoot = dav.account.url.appendingPathComponent(name, isDirectory: true)
            .appendingPathComponent("Document", isDirectory: true)
        let localRoot = localFolder(dav.account, name)
        try localDirectory(localRoot)
        if UserDefaults.standard.string(forKey: inboxOwner) == nil {
            UserDefaults.standard.set(dav.account.id + "/" + name, forKey: inboxOwner)
        }
        let support = files.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("Sync", isDirectory: true)
            .appendingPathComponent(dav.account.id, isDirectory: true)
        try files.createDirectory(at: support, withIntermediateDirectories: true)
        let manifest = support.appendingPathComponent(name + "-inbox-v2.json")
        return try await reconcile(dav, direction: settings.direction, localRoot: localRoot,
                                   remoteRoot: remoteRoot, manifest: manifest, progress: progress)
    }

    static func reconcile(_ dav: DAV, direction: SyncDirection, localRoot: URL, remoteRoot: URL,
                          manifest: URL, progress: Progress) async throws -> SyncResult {
        let files = FileManager.default
        let ledger = try Ledger(manifest)
        let local = try scanLocal(localRoot)
        let remote = try await scanRemote(dav, remoteRoot)
        let paths = Set(local.keys).union(remote.keys).sorted()
        let collisions = Dictionary(grouping: paths) { $0.precomposedStringWithCanonicalMapping.lowercased() }
            .values.filter { $0.count > 1 }.flatMap { $0 }
        var blocked = Set(collisions)
        var result = SyncResult(conflicts: collisions.sorted())

        let total = paths.filter { local[$0]?.directory != true && remote[$0]?.directory != true }.count
        var done = 0
        await progress("Document", done, total)
        for path in paths {
            try Task.checkCancellation()
            let baseline = ledger.versions[path]
            if local[path]?.directory != true && remote[path]?.directory != true {
                done += 1
                if done.isMultiple(of: 32) { await progress(tr("Đang đối chiếu"), done - 1, total) }
            }
            if blocked.contains(path) { continue }
            let components = path.split(separator: "/")
            if (1..<components.count).contains(where: { blocked.contains(components.prefix($0).joined(separator: "/")) }) {
                continue
            }
            let phone = local[path]
            let pc = remote[path]
            if let phone, let pc, phone.directory != pc.directory {
                blocked.insert(path)
                result.conflicts.append(path)
                continue
            }
            if phone?.directory == true || pc?.directory == true {
                if phone == nil || pc == nil {
                    // A removed folder stays absent on that device, and its survivor stays intact.
                    if baseline?.etag == "" {
                        blocked.insert(path)
                        continue
                    }
                    if phone != nil && direction.sends {
                        try await dav.makeFolder(remoteRoot.appendingPathComponent(path, isDirectory: true))
                    } else if pc != nil && direction.receives {
                        try localDirectory(localRoot.appendingPathComponent(path, isDirectory: true))
                    } else {
                        blocked.insert(path)
                        continue
                    }
                }
                try ledger.record(path, Version(digest: "", etag: ""))
                continue
            }
            if baseline != nil && (phone == nil || pc == nil) { continue }
            let localStamp = try phone.map { try FileStamp.read($0.url) }
            let remoteTag = pc?.etag.flatMap(strongETag)
            if let baseline, let localStamp, let remoteTag,
               baseline.local == localStamp && baseline.etag == remoteTag {
                result.skipped += 1
                continue
            }

            let phoneURL = localRoot.appendingPathComponent(path)
            let pcURL = remoteRoot.appendingPathComponent(path)
            let digest = try localStamp.map { stamp in
                if let baseline, baseline.local == stamp { return baseline.digest }
                let digest = try hash(phoneURL)
                guard try FileStamp.read(phoneURL) == stamp else {
                    throw failure(tr("Tệp iPhone vừa thay đổi: ") + phoneURL.lastPathComponent)
                }
                return digest
            }

            switch (digest, pc) {
            case let (digest?, nil) where direction.sends:
                await progress(tr("Đang gửi ") + path, done - 1, total)
                if let version = try await send(dav, from: phoneURL, to: pcURL, matching: digest, etag: nil, localStamp: localStamp) {
                    try ledger.record(path, version)
                }
                result.uploaded += 1

            case let (nil, pc?) where direction.receives:
                await progress(tr("Đang nhận ") + path, done - 1, total)
                if let version = try await receive(dav, from: pc, to: phoneURL, replacing: nil) {
                    try ledger.record(path, version)
                }
                result.downloaded += 1

            case let (digest?, pc?):
                if let baseline, let tag = remoteTag {
                    if baseline.digest == digest && baseline.etag == tag {
                        try ledger.record(path, Version(digest: digest, etag: tag, local: localStamp))
                        result.skipped += 1
                        continue
                    }
                    if baseline.etag == tag, direction.sends {
                        await progress(tr("Đang gửi ") + path, done - 1, total)
                        if let version = try await send(dav, from: phoneURL, to: pcURL, matching: digest, etag: tag, localStamp: localStamp) {
                            try ledger.record(path, version)
                        }
                        result.uploaded += 1
                        continue
                    }
                    if baseline.digest == digest, direction.receives {
                        await progress(tr("Đang nhận ") + path, done - 1, total)
                        if let version = try await receive(dav, from: pc, to: phoneURL, replacing: digest) {
                            try ledger.record(path, version)
                        }
                        result.downloaded += 1
                        continue
                    }
                }

                // Compare equal-sized pairs once when there is no verified baseline.
                if let localStamp, let remoteSize = pc.size, localStamp.size != remoteSize {
                    result.conflicts.append(path)
                    continue
                }
                await progress(tr("Đang xác minh ") + path, done - 1, total)
                let copy = try await dav.download(pc.url, etag: remoteTag)
                defer { try? files.removeItem(at: copy) }
                if try hash(copy) == digest {
                    if let tag = remoteTag {
                        try ledger.record(path, Version(digest: digest, etag: tag, local: localStamp))
                    }
                    result.skipped += 1
                } else {
                    result.conflicts.append(path)
                }
            default: break
            }
        }
        for path in Array(ledger.versions.keys) where local[path] == nil && remote[path] == nil {
            try ledger.record(path, nil)
        }
        try ledger.compact()
        await progress("Document", total, total)
        return result
    }

    private static func scanLocal(_ root: URL) throws -> [String: LocalEntry] {
        let files = FileManager.default
        let keys: Set<URLResourceKey> = [.isDirectoryKey, .isRegularFileKey, .isSymbolicLinkKey]
        var result: [String: LocalEntry] = [:]
        var pending: [(URL, String)] = [(root, "")]
        while let (folder, prefix) = pending.popLast() {
            try Task.checkCancellation()
            for url in try files.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(keys), options: .skipsHiddenFiles) {
                let info = try url.resourceValues(forKeys: keys)
                guard info.isSymbolicLink != true, info.isDirectory == true || info.isRegularFile == true,
                      !url.lastPathComponent.contains("\\") else { continue }
                let path = prefix + url.lastPathComponent
                result[path] = LocalEntry(url: url, directory: info.isDirectory == true)
                if info.isDirectory == true { pending.append((url, path + "/")) }
            }
        }
        return result
    }

    private static func scanRemote(_ dav: DAV, _ root: URL) async throws -> [String: DAVEntry] {
        var result: [String: DAVEntry] = [:]
        var pending: [(URL, String)] = [(root, "")]
        while let (folder, prefix) = pending.popLast() {
            try Task.checkCancellation()
            for entry in try await dav.list(folder) where !entry.name.hasPrefix(".") {
                let path = prefix + entry.name
                result[path] = entry
                if entry.directory { pending.append((entry.url, path + "/")) }
            }
        }
        return result
    }

    private static func localDirectory(_ url: URL) throws {
        let files = FileManager.default
        let keys: Set<URLResourceKey> = [.isDirectoryKey, .isSymbolicLinkKey]
        // Reject folder links and non-directory nodes before touching local files.
        for component in [url.deletingLastPathComponent(), url] {
            if let info = try? component.resourceValues(forKeys: keys) {
                guard info.isSymbolicLink != true, info.isDirectory == true else {
                    throw failure("Đường dẫn đồng bộ không phải thư mục bình thường: \(component.lastPathComponent).")
                }
            }
        }
        try files.createDirectory(at: url, withIntermediateDirectories: true)
    }

    private static func strongETag(_ value: String) -> String? {
        value.hasPrefix("\"") && value.hasSuffix("\"") ? value : nil
    }

    private static func hash(_ url: URL) throws -> String {
        let values = try url.resourceValues(forKeys: [.isRegularFileKey, .isSymbolicLinkKey])
        guard values.isRegularFile == true, values.isSymbolicLink != true else {
            throw failure(tr("Không thể đồng bộ liên kết hoặc tệp đặc biệt."))
        }
        let file = try FileHandle(forReadingFrom: url)
        defer { try? file.close() }
        var hash = SHA256()
        while let chunk = try file.read(upToCount: 1024 * 1024), !chunk.isEmpty {
            try Task.checkCancellation()
            hash.update(data: chunk)
        }
        return hash.finalize().map { String(format: "%02x", $0) }.joined()
    }

    private static func send(_ dav: DAV, from local: URL, to remote: URL, matching digest: String,
                             etag: String?, localStamp: FileStamp?) async throws -> Version? {
        let files = FileManager.default
        let snapshot = files.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try files.copyItem(at: local, to: snapshot)
        defer { try? files.removeItem(at: snapshot) }
        guard try hash(snapshot) == digest else { throw failure(tr("Tệp iPhone vừa thay đổi: ") + local.lastPathComponent) }
        let savedTag = try await dav.upload(snapshot, to: remote, etag: etag).flatMap(strongETag)
        return savedTag.map { Version(digest: digest, etag: $0, local: localStamp) }
    }

    private static func receive(_ dav: DAV, from remote: DAVEntry, to local: URL,
                                replacing expected: String?) async throws -> Version? {
        let files = FileManager.default
        let tag = remote.etag.flatMap(strongETag)
        let temp = try await dav.download(remote.url, etag: tag)
        defer { try? files.removeItem(at: temp) }
        let digest = try hash(temp)
        try localDirectory(local.deletingLastPathComponent())
        if let expected {
            guard try hash(local) == expected else { throw failure(tr("Tệp iPhone vừa thay đổi: ") + local.lastPathComponent) }
            _ = try files.replaceItemAt(local, withItemAt: temp)
        } else {
            try files.moveItem(at: temp, to: local)
        }
        let stamp = try FileStamp.read(local)
        return tag.map { Version(digest: digest, etag: $0, local: stamp) }
    }
}
