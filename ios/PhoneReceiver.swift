import Foundation
import Network
import SwiftUI

@MainActor
final class PhoneReceiver: ObservableObject {
    struct FileOffer: Decodable {
        let id: String
        let fileName: String
        let size: Int64

        var valid: Bool {
            !fileName.isEmpty && fileName.utf8.count <= 240 && ![".", ".."].contains(fileName) &&
                !fileName.hasPrefix(".") && !fileName.contains("/") && !fileName.contains("\\") &&
                !fileName.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains) &&
                size >= 0 && size <= 2 * 1024 * 1024 * 1024
        }
    }

    struct Incoming: Decodable {
        struct Sender: Decodable { let alias: String }
        let info: Sender
        let files: [String: FileOffer]
    }

    struct Prompt: Identifiable {
        let id = UUID()
        let sender: String
        let names: [String]
    }

    struct Accepted: Encodable {
        let sessionId: String
        let files: [String: String]
    }

    private struct Ticket {
        let source: String
        let key: String
        let files: [String: FileOffer]
        var tokens: [String: String]
        var expiry: Date
        var uploading: String?
    }

    @Published private(set) var active = false
    @Published var prompt: Prompt?
    @Published var status = ""
    @Published var received = 0
    @Published private(set) var progress: NetworkMeter?
    private var listener: NWListener?
    private var pending: CheckedContinuation<Bool, Never>?
    private var ticket: Ticket?
    private var connections: [UUID: NWConnection] = [:]
    private let queue = DispatchQueue(label: "app.tranferit.receiver", qos: .utility)
    private let fingerprint = UUID().uuidString

    static let downloads = FolderSync.documents.appendingPathComponent("Download", isDirectory: true)

    func start() {
        guard listener == nil else { return }
        do {
            let params = NWParameters.tcp
            params.requiredInterfaceType = .wifi
            let server = try NWListener(using: params)
            server.service = NWListener.Service(name: "TranferIt iPhone", type: "_tranferit-recv._tcp")
            server.stateUpdateHandler = { [weak self] state in
                Task { @MainActor in
                    guard let self, self.listener === server else { return }
                    if case .ready = state {
                        self.status = String(format: tr("Đang chờ thiết bị trong Wi-Fi (cổng %d)."), Int(server.port?.rawValue ?? 0))
                    } else if case .failed(let error) = state {
                        self.stop()
                        self.status = error.localizedDescription
                    }
                }
            }
            server.newConnectionHandler = { [weak self] connection in
                Task { @MainActor in self?.take(connection) }
            }
            listener = server
            received = 0
            active = true
            status = tr("Đang bật nhận tệp…")
            server.start(queue: queue)
        } catch { status = error.localizedDescription }
    }

    func stop() {
        listener?.cancel()
        listener = nil
        active = false
        decide(false)
        ticket = nil
        progress = nil
        for connection in connections.values { connection.cancel() }
        connections.removeAll()
        status = tr("Đã tắt nhận tệp.")
    }

    func decide(_ allow: Bool) {
        let decision = pending
        pending = nil
        prompt = nil
        decision?.resume(returning: allow)
    }

    fileprivate func info() -> [String: Any] {
        ["alias":"TranferIt iPhone", "version":"2.2", "deviceModel":"iPhone",
         "deviceType":"mobile", "fingerprint":fingerprint, "protocol":"http",
         "port":Int(listener?.port?.rawValue ?? 0)]
    }

    fileprivate func ask(_ offer: Incoming, source: String) async -> Accepted? {
        if let ticket, ticket.expiry <= Date(), ticket.uploading == nil { self.ticket = nil }
        guard active, ticket == nil, pending == nil,
              (1...128).contains(offer.files.count),
              offer.files.allSatisfy({ $0.key == $0.value.id && $0.key.utf8.count <= 128 && $0.value.valid }) else { return nil }
        let request = Prompt(sender: String(offer.info.alias.prefix(80)), names: offer.files.values.map(\.fileName).sorted())
        let allowed = await withCheckedContinuation { (decision: CheckedContinuation<Bool, Never>) in
            pending = decision
            prompt = request
            Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: 20_000_000_000)
                if self?.prompt?.id == request.id { self?.decide(false) }
            }
        }
        guard allowed, active else { return nil }
        let id = UUID().uuidString
        let tokens = offer.files.mapValues { _ in UUID().uuidString }
        ticket = Ticket(source: source, key: id, files: offer.files, tokens: tokens, expiry: Date().addingTimeInterval(600))
        status = String(format: tr("Đang chờ tải %d tệp…"), tokens.count)
        return Accepted(sessionId: id, files: tokens)
    }

    fileprivate func begin(session: String, file: String, token: String, source: String, length: Int64) -> FileOffer? {
        guard let stored = ticket, stored.expiry > Date(), stored.source == source, stored.key == session,
              stored.tokens[file] == token, stored.uploading == nil, let offered = stored.files[file], offered.size == length else {
            return nil
        }
        ticket?.uploading = file
        status = tr("Đang nhận ") + offered.fileName
        progress = NetworkMeter(total: offered.size)
        return offered
    }

    fileprivate func update(session: String, file: String, bytes: Int64) {
        guard ticket?.key == session, ticket?.uploading == file else { return }
        progress?.bytes = bytes
    }

    fileprivate func finish(session: String, file: String, saved: Bool) {
        guard ticket?.key == session, ticket?.uploading == file else { return }
        ticket?.uploading = nil
        progress = nil
        guard saved else { status = tr("Tệp nhận bị gián đoạn."); return }
        ticket?.tokens.removeValue(forKey: file)
        ticket?.expiry = Date().addingTimeInterval(600)
        received += 1
        status = String(format: tr("Đã nhận %d tệp vào Download."), received)
        if ticket?.tokens.isEmpty == true { ticket = nil }
    }

    fileprivate func cancel(session: String, source: String) {
        if ticket?.key == session, ticket?.source == source { ticket = nil; progress = nil }
    }

    private func take(_ connection: NWConnection) {
        guard active, connections.count < 8,
              case .hostPort(let host, _) = connection.endpoint else { connection.cancel(); return }
        let id = UUID()
        connections[id] = connection
        connection.start(queue: queue)
        Task.detached(priority: .utility) { [weak self] in
            defer { connection.cancel() }
            if let self {
                await PhoneHTTP(connection).handle(self, source: "\(host)")
                await self.release(id)
            }
        }
    }

    private func release(_ id: UUID) { connections.removeValue(forKey: id) }
}

private final class PhoneHTTP {
    let connection: NWConnection
    private var buffer = Data()
    private let idle: ReceiveIdleMonitor

    struct IncomingRequest {
        let method: String
        let url: URLComponents
        let length: Int64
    }

    init(_ connection: NWConnection) {
        self.connection = connection
        idle = ReceiveIdleMonitor(connection)
    }

    func handle(_ receiver: PhoneReceiver, source: String) async {
        defer { idle.timer.cancel() }
        do {
            let request = try await head()
            switch (request.method, request.url.path) {
            case ("GET", "/api/localsend/v2/info"), ("POST", "/api/localsend/v2/register"):
                guard request.length <= 16_384 else { try await reply(413); return }
                _ = try await bytes(Int(request.length))
                let data = try await JSONSerialization.data(withJSONObject: receiver.info())
                try await reply(200, data)
            case ("POST", "/api/localsend/v2/prepare-upload"):
                guard request.length <= 524_288 else { try await reply(413); return }
                let offer = try await JSONDecoder().decode(PhoneReceiver.Incoming.self, from: bytes(Int(request.length)))
                guard let accepted = await receiver.ask(offer, source: source) else { try await reply(403); return }
                try await reply(200, JSONEncoder().encode(accepted))
            case ("POST", "/api/localsend/v2/upload"):
                let session = parameter("sessionId", request.url)
                let id = parameter("fileId", request.url)
                let token = parameter("token", request.url)
                guard let offer = await receiver.begin(session: session, file: id, token: token, source: source, length: request.length)
                else { try await reply(403); return }
                do {
                    try await save(offer) { bytes in
                        await receiver.update(session: session, file: id, bytes: bytes)
                    }
                    await receiver.finish(session: session, file: id, saved: true)
                    try await reply(200)
                } catch {
                    await receiver.finish(session: session, file: id, saved: false)
                    try await reply(400)
                }
            case ("POST", "/api/localsend/v2/cancel"):
                await receiver.cancel(session: parameter("sessionId", request.url), source: source)
                try await reply(200)
            default: try await reply(404)
            }
        } catch { try? await reply(400) }
    }

    private func parameter(_ name: String, _ url: URLComponents) -> String {
        url.queryItems?.first { $0.name == name }?.value ?? ""
    }

    private func head() async throws -> IncomingRequest {
        let delimiter = Data([13, 10, 13, 10])
        while buffer.range(of: delimiter) == nil {
            guard buffer.count < 16_384 else { throw failure(tr("Header quá lớn.")) }
            buffer.append(try await packet())
        }
        guard let boundary = buffer.range(of: delimiter), boundary.lowerBound - buffer.startIndex <= 16_384,
              let text = String(data: buffer[..<boundary.lowerBound], encoding: .utf8) else { throw failure(tr("Header lỗi.")) }
        buffer.removeSubrange(buffer.startIndex..<boundary.upperBound)
        let lines = text.components(separatedBy: "\r\n")
        let first = lines.first?.split(separator: " ") ?? []
        guard first.count == 3, first[1].hasPrefix("/api/localsend/v2/"),
              let url = URLComponents(string: String(first[1])) else { throw failure(tr("Request lỗi.")) }
        var length: Int64?
        for line in lines.dropFirst() {
            let fields = line.split(separator: ":", maxSplits: 1)
            guard fields.count == 2 else { throw failure(tr("Header lỗi.")) }
            let name = fields[0].lowercased()
            if name == "transfer-encoding" { throw failure(tr("Request lỗi.")) }
            if name == "content-length" {
                guard length == nil, let value = Int64(fields[1].trimmingCharacters(in: .whitespaces)),
                      (0...2 * 1024 * 1024 * 1024).contains(value) else { throw failure(tr("Kích thước tệp lỗi.")) }
                length = value
            }
        }
        return IncomingRequest(method: String(first[0]), url: url, length: length ?? 0)
    }

    private func packet() async throws -> Data {
        let data = try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Data, Error>) in
            connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { data, _, _, error in
                if let error { continuation.resume(throwing: error) }
                else if let data, !data.isEmpty { continuation.resume(returning: data) }
                else { continuation.resume(throwing: failure("Kết nối bị ngắt.")) }
            }
        }
        idle.mark()
        return data
    }

    private func bytes(_ length: Int) async throws -> Data {
        while buffer.count < length { buffer.append(try await packet()) }
        let result = Data(buffer.prefix(length))
        buffer.removeFirst(length)
        return result
    }

    private func save(_ offer: PhoneReceiver.FileOffer, progress: (Int64) async -> Void) async throws {
        let files = FileManager.default
        let directory = await PhoneReceiver.downloads
        try files.createDirectory(at: directory, withIntermediateDirectories: true)
        let temporary = directory.appendingPathComponent("." + UUID().uuidString)
        guard files.createFile(atPath: temporary.path, contents: nil) else { throw failure(tr("Không ghi được tệp.")) }
        defer { try? files.removeItem(at: temporary) }
        let output = try FileHandle(forWritingTo: temporary)
        defer { try? output.close() }
        var remaining = offer.size
        var lastUpdate = ProcessInfo.processInfo.systemUptime
        while remaining > 0 {
            let amount = Int(min(remaining, 65_536))
            try output.write(contentsOf: try await bytes(amount))
            remaining -= Int64(amount)
            let now = ProcessInfo.processInfo.systemUptime
            if remaining == 0 || now - lastUpdate >= 0.25 {
                await progress(offer.size - remaining)
                lastUpdate = now
            }
        }
        try output.synchronize()
        let original = directory.appendingPathComponent(offer.fileName)
        for index in 0..<1000 {
            let base = original.deletingPathExtension().lastPathComponent
            let ext = original.pathExtension
            let name = index == 0 ? offer.fileName : "\(base) (\(index))" + (ext.isEmpty ? "" : "." + ext)
            let target = directory.appendingPathComponent(name)
            do { try files.moveItem(at: temporary, to: target); return }
            catch { if !files.fileExists(atPath: target.path) { throw error } }
        }
        throw failure(tr("Không tìm được tên tệp trống."))
    }

    private func reply(_ code: Int, _ data: Data = Data()) async throws {
        let reason = code == 200 ? "OK" : code == 403 ? "Forbidden" : code == 404 ? "Not Found" : "Bad Request"
        var response = Data("HTTP/1.1 \(code) \(reason)\r\nContent-Type: application/json\r\nContent-Length: \(data.count)\r\nConnection: close\r\n\r\n".utf8)
        response.append(data)
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            connection.send(content: response, contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { error in
                if let error { continuation.resume(throwing: error) }
                else { continuation.resume() }
            })
        }
    }
}


private final class ReceiveIdleMonitor: @unchecked Sendable {
    let timer = DispatchSource.makeTimerSource(queue: DispatchQueue.global(qos: .utility))
    private let lock = NSLock()
    private var lastData = ProcessInfo.processInfo.systemUptime

    init(_ connection: NWConnection) {
        timer.schedule(deadline: .now() + .seconds(30), repeating: .seconds(5))
        timer.setEventHandler { [weak self] in
            guard let self else { return }
            let expired = self.lock.withLock { ProcessInfo.processInfo.systemUptime - self.lastData >= 120 }
            if expired { connection.cancel() }
        }
        timer.resume()
    }

    func mark() { lock.withLock { lastData = ProcessInfo.processInfo.systemUptime } }
}
