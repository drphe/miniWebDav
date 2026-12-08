import Foundation

@main
struct SyncChecks {
    static func main() async throws {
        let root = URL(string: CommandLine.arguments[1])!
        let dav = DAV(Account(url: root, user: "fixture", password: "test", certificate: nil))
        let target = root.appendingPathComponent("documents", isDirectory: true)
        let local = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: local) }
        let files = local.appendingPathComponent("files", isDirectory: true)
        let manifest = local.appendingPathComponent("sync.json")
        try FileManager.default.createDirectory(at: files, withIntermediateDirectories: true)
        try Data("already here".utf8).write(to: files.appendingPathComponent("a.txt"))

        func sync() async throws -> SyncResult {
            try await FolderSync.reconcile(dav, direction: .both, localRoot: files, remoteRoot: target, manifest: manifest) { _, _, _ in }
        }

        // The first file matches. The next download fails, leaving no completed snapshot.
        do {
            _ = try await sync()
            throw failure("The fixture should interrupt the first run.")
        } catch {
            guard !FileManager.default.fileExists(atPath: manifest.path),
                  FileManager.default.fileExists(atPath: manifest.appendingPathExtension("journal").path),
                  error.localizedDescription.contains("503") else { throw error }
        }

        let resumed = try await sync()
        guard resumed.skipped == 1, resumed.downloaded == 1 && resumed.uploaded == 0 else {
            throw failure("Resume did not skip the already-verified file.")
        }
        let unchanged = try await sync()
        guard unchanged.skipped == 2 && unchanged.uploaded == 0 && unchanged.downloaded == 0 else {
            throw failure("Unchanged files were not skipped.")
        }

        try Data("locally edit".utf8).write(to: files.appendingPathComponent("a.txt"))
        let modified = try await sync()
        guard modified.skipped == 1 && modified.uploaded == 1 && modified.downloaded == 0 else {
            throw failure("A local edit was not sent.")
        }

        let previews: [(String, Int64)] = [("preview", 524_288), ("preview-chunked", -1)]
        for (path, expected) in previews {
            let progress = ProgressRecorder()
            let downloaded = try await dav.download(root.appendingPathComponent(path), progress: TransferProgress { done, total in
                progress.append(done, total)
            })
            defer { try? FileManager.default.removeItem(at: downloaded) }
            guard try Data(contentsOf: downloaded).count == 524_288, progress.sawIntermediate(expected: expected) else {
                throw failure("No intermediate progress for " + path)
            }
        }
        do {
            _ = try await dav.download(root.appendingPathComponent("missing-preview"), progress: TransferProgress { _, _ in })
            throw failure("Missing preview was accepted.")
        } catch {
            guard error.localizedDescription.contains("404") else { throw error }
        }
        print("Sync journal, unchanged file skipping, changed file upload, and preview progress verified.")
    }
}

private final class ProgressRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var counts: [(Int64, Int64)] = []
    func append(_ received: Int64, _ total: Int64) { lock.withLock { counts.append((received, total)) } }
    func sawIntermediate(expected: Int64) -> Bool {
        lock.withLock { counts.contains { $0.0 > 0 && $0.0 < 524_288 && (expected < 0 ? $0.1 <= 0 : $0.1 == expected) } }
    }
}
