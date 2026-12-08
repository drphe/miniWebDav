import CryptoKit
import Foundation
import Security

struct Account: Codable, Identifiable {
    var url: URL
    var user: String
    var password: String
    var certificate: Data?

    var id: String {
        SHA256.hash(data: Data((url.absoluteString + "\n" + user).utf8))
            .map { String(format: "%02x", $0) }.joined()
    }

    static func endpoint(_ address: String) throws -> URL {
        let value = address.trimmingCharacters(in: .whitespacesAndNewlines)
        var parts = URLComponents(string: value.contains("://") ? value : "https://" + value)
        guard let scheme = parts?.scheme?.lowercased(), ["http", "https"].contains(scheme),
              let host = parts?.host, !host.isEmpty, parts?.user == nil, parts?.password == nil,
              parts?.query == nil, parts?.fragment == nil, let path = parts?.path, ["", "/"].contains(path)
        else { throw failure(tr("Nhập URL gốc của TranferIt, ví dụ http://192.168.1.10:8080.")) }
        parts?.scheme = scheme
        parts?.path = "/"
        guard let url = parts?.url, (1...65535).contains(url.port ?? 443) else {
            throw failure(tr("Địa chỉ hoặc cổng máy chủ không hợp lệ."))
        }
        return url
    }
}

enum AccountStore {
    static var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.tranferit.ios.connection",
         kSecAttrAccount as String: "current"]
    }

    static func load() -> [Account] {
        var search = query
        search[kSecReturnData as String] = true
        var result: CFTypeRef?
        guard SecItemCopyMatching(search as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data else { return [] }
        let decoder = JSONDecoder()
        if let accounts = try? decoder.decode([Account].self, from: data) { return accounts }
        return (try? decoder.decode(Account.self, from: data)).map { [$0] } ?? []
    }

    static func save(_ accounts: [Account]) throws {
        if accounts.isEmpty { try clear(); return }
        let bytes = try JSONEncoder().encode(accounts)
        let changes = [kSecValueData as String: bytes]
        var status = SecItemUpdate(query as CFDictionary, changes as CFDictionary)
        if status == errSecItemNotFound {
            var entry = query
            entry[kSecValueData as String] = bytes
            entry[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(entry as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw failure("Không lưu được tài khoản vào Keychain (\(status)).") }
    }

    private static func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw failure("Không xóa được tài khoản khỏi Keychain (\(status)).")
        }
    }
}

func tr(_ key: String) -> String {
    guard UserDefaults.standard.string(forKey: "language") == "en",
          let path = Bundle.main.path(forResource: "en", ofType: "lproj"),
          let translations = Bundle(path: path) else { return key }
    return translations.localizedString(forKey: key, value: key, table: nil)
}

func failure(_ message: String) -> NSError {
    NSError(domain: "TranferIt", code: 1, userInfo: [NSLocalizedDescriptionKey: tr(message)])
}

final class DAVSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    let home: URL
    private let anchors: [SecCertificate]
    private let certificateDownload: Bool
    private let allowSystemTrust: Bool

    init(_ account: Account) {
        home = account.url
        anchors = Self.certificates(account.certificate.map { [$0] } ?? [])
        certificateDownload = false
        allowSystemTrust = anchors.isEmpty
    }

    init(transferHost: URL, certificates: [Data]) {
        home = transferHost
        anchors = Self.certificates(certificates)
        certificateDownload = false
        allowSystemTrust = true
    }

    private static func certificates(_ data: [Data]) -> [SecCertificate] {
        data.compactMap { SecCertificateCreateWithData(nil, $0 as CFData) }
    }

    init(certificateHost: URL) {
        home = certificateHost
        anchors = []
        certificateDownload = true
        allowSystemTrust = false
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let answer = challengeResponse(challenge)
        completionHandler(answer.0, answer.1)
    }

    func challengeResponse(_ challenge: URLAuthenticationChallenge,
                           evaluateSystemTrust: Bool = false) -> (URLSession.AuthChallengeDisposition, URLCredential?) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              space.host.caseInsensitiveCompare(home.host ?? "") == .orderedSame,
              space.port == (home.port ?? 443), let trust = space.serverTrust
        else { return (.performDefaultHandling, nil) }
        // Only certificate setup can fetch public CA bytes before fingerprint confirmation.
        if certificateDownload { return (.useCredential, URLCredential(trust: trust)) }
        if anchors.isEmpty {
            guard evaluateSystemTrust else { return (.performDefaultHandling, nil) }
            return SecTrustEvaluateWithError(trust, nil)
                ? (.useCredential, URLCredential(trust: trust)) : (.rejectProtectionSpace, nil)
        }
        if allowSystemTrust, SecTrustEvaluateWithError(trust, nil) {
            return (.useCredential, URLCredential(trust: trust))
        }

        let policy = SecPolicyCreateSSL(true, space.host as CFString)
        guard SecTrustSetPolicies(trust, policy) == errSecSuccess,
              SecTrustSetAnchorCertificates(trust, anchors as CFArray) == errSecSuccess,
              SecTrustSetAnchorCertificatesOnly(trust, true) == errSecSuccess,
              SecTrustEvaluateWithError(trust, nil)
        else { return (.rejectProtectionSpace, nil) }
        return (.useCredential, URLCredential(trust: trust))
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        urlSession(session, didReceive: challenge, completionHandler: completionHandler)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

struct DAVEntry: Identifiable {
    var id: URL { url }
    let url: URL
    let name: String
    let directory: Bool
    let etag: String?
    let size: Int64?
    let modified: Date?
}

struct SharedFolder: Decodable, Identifiable {
    var id: String { name }
    let name: String
    let kind: String
    let writable: Bool
}

struct LocalCertificate: Identifiable {
    var id: String { fingerprint }
    let host: URL
    let data: Data
    var fingerprint: String { SHA256.hash(data: data).map { String(format: "%02X", $0) }.joined() }

    static func savedAnchors(for host: URL, accounts: [Account], defaults: UserDefaults = .standard) -> [Data] {
        if let saved = defaults.data(forKey: storageKey(host)) { return [saved] }
        // A PC account may use its .local name while its QR uses an IP. TLS still verifies the QR host.
        return Array(Set(accounts.compactMap(\.certificate)))
    }

    func saveForQRConnections(defaults: UserDefaults = .standard) {
        defaults.set(data, forKey: Self.storageKey(host))
    }

    private static func storageKey(_ host: URL) -> String {
        "qrCA." + (host.host?.lowercased() ?? "") + ":" + String(host.port ?? 443)
    }

    static func setupPort(_ raw: String) throws -> Int? {
        let value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if value.isEmpty { return nil }
        guard let port = Int(value), (1...65535).contains(port) else {
            throw failure("Cổng cài chứng chỉ phải từ 1 đến 65535.")
        }
        return port
    }

    static func download(from host: URL, setupPort: Int? = nil) async throws -> Self {
        guard host.scheme == "https" else { throw failure(tr("Nhập địa chỉ HTTPS để tải chứng chỉ.")) }
        if setupPort == nil, let data = try? await fetch(host, bootstrap: true) {
            return Self(host: host, data: data)
        }
        var setup = URLComponents(url: host, resolvingAgainstBaseURL: false)
        setup?.scheme = "http"
        let port = host.port ?? 443
        setup?.port = setupPort ?? (port == 65535 ? port - 1 : port + 1)
        guard let url = setup?.url else { throw failure(tr("Địa chỉ cài chứng chỉ không hợp lệ.")) }
        do {
            return Self(host: host, data: try await fetch(url, bootstrap: false))
        } catch {
            throw failure(tr("Không tải được CA. Kiểm tra cùng Wi-Fi, tường lửa và nhập cổng từ dòng Trang cài chứng chỉ trong TranferIt Windows."))
        }
    }

    private static func fetch(_ host: URL, bootstrap: Bool) async throws -> Data {
        let config = URLSessionConfiguration.ephemeral
        config.urlCredentialStorage = nil
        config.httpShouldSetCookies = false
        config.timeoutIntervalForRequest = 6
        config.timeoutIntervalForResource = 10
        let account = Account(url: host, user: "", password: "", certificate: nil)
        let delegate = bootstrap ? DAVSessionDelegate(certificateHost: host) : DAVSessionDelegate(account)
        let session = URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let url = host.appendingPathComponent(".tranferit-trust").appendingPathComponent("TranferIt-Local-CA.cer")
        let (stream, response) = try await session.bytes(from: url)
        guard let http = response as? HTTPURLResponse, http.statusCode == 200,
              http.mimeType == "application/x-x509-ca-cert" else { throw failure(tr("Máy chủ chưa cung cấp CA.")) }
        var data = Data()
        for try await byte in stream {
            guard data.count < 65536 else { throw failure(tr("Tệp chứng chỉ vượt giới hạn.")) }
            data.append(byte)
        }
        guard SecCertificateCreateWithData(nil, data as CFData) != nil else { throw failure(tr("Chứng chỉ không hợp lệ.")) }
        return data
    }
}

private final class DAVListing: NSObject, XMLParserDelegate {
    struct Resource {
        var href = ""
        var isFolder = false
        var etag: String?
        var size: Int64?
        var modified: Date?
    }

    var resources: [Resource] = []
    private var resource: Resource?
    private var field = ""
    private var value = ""
    private var successfulProperties = false
    private var candidateETag: String?
    private var candidateSize: Int64?
    private var candidateModified: Date?
    private let httpDate: DateFormatter = {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.calendar = Calendar(identifier: .gregorian)
        format.timeZone = TimeZone(secondsFromGMT: 0)
        format.dateFormat = "EEE, dd MMM yyyy HH:mm:ss z"
        return format
    }()
    private var candidateFolder = false
    private var readingProperties = false
    var multistatus = false

    func parser(_ parser: XMLParser, didStartElement elementName: String, namespaceURI: String?,
                qualifiedName qName: String?, attributes attributeDict: [String: String]) {
        guard namespaceURI == "DAV:" else { return }
        switch elementName {
        case "multistatus": multistatus = true
        case "response": resource = Resource()
        case "propstat":
            readingProperties = true
            successfulProperties = false
            candidateETag = nil
            candidateSize = nil
            candidateModified = nil
            candidateFolder = false
        case "collection" where readingProperties: candidateFolder = true
        case "href" where !readingProperties, "getetag" where readingProperties,
             "getcontentlength" where readingProperties, "getlastmodified" where readingProperties,
             "status" where readingProperties:
            field = elementName
            value = ""
        default: break
        }
    }

    func parser(_ parser: XMLParser, foundCharacters string: String) {
        if !field.isEmpty { value += string }
    }

    func parser(_ parser: XMLParser, didEndElement elementName: String, namespaceURI: String?, qualifiedName qName: String?) {
        guard namespaceURI == "DAV:" else { return }
        if field == elementName {
            let text = value.trimmingCharacters(in: .whitespacesAndNewlines)
            switch field {
            case "href": resource?.href = text
            case "getetag": candidateETag = text
            case "getcontentlength": candidateSize = Int64(text).flatMap { $0 >= 0 ? $0 : nil }
            case "getlastmodified": candidateModified = httpDate.date(from: text)
            case "status": successfulProperties = text.split(separator: " ").dropFirst().first == "200"
            default: break
            }
            field = ""
        }
        if elementName == "propstat" {
            if successfulProperties {
                if candidateFolder { resource?.isFolder = true }
                if let candidateETag { resource?.etag = candidateETag }
                if let candidateSize { resource?.size = candidateSize }
                if let candidateModified { resource?.modified = candidateModified }
            }
            readingProperties = false
        }
        if elementName == "response", let resource {
            if !resource.href.isEmpty { resources.append(resource) }
            self.resource = nil
        }
    }
}

final class DAV {
    let account: Account
    private let session: URLSession
    private let trust: DAVSessionDelegate

    init(_ account: Account, wifiOnly: Bool = false) {
        self.account = account
        trust = DAVSessionDelegate(account)
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCredentialStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 20
        configuration.allowsCellularAccess = !wifiOnly
        configuration.allowsExpensiveNetworkAccess = !wifiOnly
        session = URLSession(configuration: configuration, delegate: trust, delegateQueue: nil)
    }

    deinit { session.finishTasksAndInvalidate() }

    private func request(_ url: URL, _ method: String) -> URLRequest {
        var request = URLRequest(url: url)
        request.httpMethod = method
        let credentials = Data((account.user + ":" + account.password).utf8).base64EncodedString()
        request.setValue("Basic " + credentials, forHTTPHeaderField: "Authorization")
        request.setValue("TranferIt-iOS/1.1", forHTTPHeaderField: "User-Agent")
        return request
    }

    private func checked(_ response: URLResponse, accepts: Range<Int> = 200..<300) throws -> HTTPURLResponse {
        guard let http = response as? HTTPURLResponse else { throw failure(tr("Phản hồi máy chủ không hợp lệ.")) }
        guard accepts.contains(http.statusCode) else {
            switch http.statusCode {
            case 401: throw failure(tr("Tên đăng nhập hoặc mật khẩu không đúng."))
            case 403, 405: throw failure(String(format: tr("Máy chủ từ chối thao tác WebDAV (HTTP %d). Hãy kiểm tra quyền thư mục và địa chỉ LAN."), http.statusCode))
            case 412: throw failure(tr("Tệp đã thay đổi trong lúc đồng bộ. Hãy làm mới và thử lại."))
            default: throw failure(String(format: tr("Máy chủ trả về HTTP %d."), http.statusCode))
            }
        }
        return http
    }

    func syncShares() async throws -> [String] {
        let url = account.url.appendingPathComponent(".tranferit-sync", isDirectory: true)
        let (data, response) = try await session.data(for: request(url, "GET"))
        if (response as? HTTPURLResponse)?.statusCode == 404 {
            throw failure(tr("Máy chủ chưa mở danh sách Sync. Hãy cập nhật TranferIt trên PC lên v0.10.8 trở lên."))
        }
        _ = try checked(response)
        return try JSONDecoder().decode([String].self, from: data).filter {
            !$0.isEmpty && $0.utf8.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95 }
        }
    }

    func sharedFolders() async throws -> [SharedFolder] {
        let url = account.url.appendingPathComponent(".tranferit-shares", isDirectory: true)
        let (data, response) = try await session.data(for: request(url, "GET"))
        if (response as? HTTPURLResponse)?.statusCode == 404 { return [] }
        _ = try checked(response)
        return try JSONDecoder().decode([SharedFolder].self, from: data)
    }

    func list(_ folder: URL) async throws -> [DAVEntry] {
        var query = request(folder, "PROPFIND")
        query.setValue("1", forHTTPHeaderField: "Depth")
        query.setValue("application/xml; charset=utf-8", forHTTPHeaderField: "Content-Type")
        query.httpBody = Data("<d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/><d:getetag/><d:getcontentlength/><d:getlastmodified/></d:prop></d:propfind>".utf8)
        let (data, response) = try await session.data(for: query)
        _ = try checked(response, accepts: 207..<208)
        return try Self.directoryEntries(data, in: folder)
    }

    static func directoryEntries(_ data: Data, in folder: URL) throws -> [DAVEntry] {
        let listing = DAVListing()
        let parser = XMLParser(data: data)
        parser.shouldProcessNamespaces = true
        parser.externalEntityResolvingPolicy = .never
        parser.delegate = listing
        guard parser.parse(), listing.multistatus,
              let parent = URLComponents(url: folder, resolvingAgainstBaseURL: true),
              let parentPath = pathSegments(parent.percentEncodedPath) else {
            throw failure(tr("Danh sách WebDAV không hợp lệ."))
        }
        var entries: [DAVEntry] = []
        var seen = Set<URL>()
        for resource in listing.resources {
            guard let resolved = URL(string: resource.href, relativeTo: folder)?.absoluteURL,
                  let target = URLComponents(url: resolved, resolvingAgainstBaseURL: true),
                  sameOrigin(parent, target),
                  target.user == nil, target.password == nil, target.query == nil, target.fragment == nil,
                  let parts = pathSegments(target.percentEncodedPath),
                  parts.count == parentPath.count + 1,
                  parts.dropLast().elementsEqual(parentPath),
                  let name = parts.last else { continue }
            let url = folder.appendingPathComponent(name, isDirectory: resource.isFolder)
            if seen.insert(url).inserted {
                entries.append(DAVEntry(url: url, name: name, directory: resource.isFolder, etag: resource.etag, size: resource.size,
                                        modified: resource.modified))
            }
        }
        return entries.sorted {
            if $0.directory != $1.directory { return $0.directory }
            return $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
    }

    static func sameOrigin(_ a: URLComponents, _ b: URLComponents) -> Bool {
        guard let scheme = a.scheme?.lowercased(), scheme == b.scheme?.lowercased(),
              let host = a.host?.lowercased(), host == b.host?.lowercased() else { return false }
        let defaultPort = scheme == "https" ? 443 : 80
        return (a.port ?? defaultPort) == (b.port ?? defaultPort)
    }

    private static func pathSegments(_ path: String) -> [String]? {
        var names: [String] = []
        for raw in path.split(separator: "/") {
            guard let name = raw.removingPercentEncoding, !name.isEmpty, name != ".", name != "..",
                  !name.contains("/"), !name.contains("\\"), !name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
            else { return nil }
            names.append(name)
        }
        return names
    }

    func download(_ url: URL, etag: String? = nil, progress: TransferProgress? = nil) async throws -> URL {
        var download = request(url, "GET")
        if let etag { download.setValue(etag, forHTTPHeaderField: "If-Match") }
        let file: URL?
        let response: URLResponse
        if let progress {
            (file, response) = try await InteractiveDownload(trust: trust, progress: progress.report).run(download)
        } else {
            let payload = try await session.download(for: download)
            (file, response) = (payload.0, payload.1)
        }
        do {
            _ = try checked(response, accepts: 200..<201)
            guard let file else { throw failure(tr("Không lưu được tệp tải xuống.")) }
            return file
        } catch {
            if let file { try? FileManager.default.removeItem(at: file) }
            throw error
        }
    }

    func upload(_ file: URL, to url: URL, etag: String? = nil, timeout: TimeInterval? = nil) async throws -> String? {
        var upload = request(url, "PUT")
        if let timeout { upload.timeoutInterval = timeout }
        upload.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        upload.setValue(etag ?? "*", forHTTPHeaderField: etag == nil ? "If-None-Match" : "If-Match")
        let (_, response) = try await session.upload(for: upload, fromFile: file)
        return try checked(response).value(forHTTPHeaderField: "ETag")
    }

    func makeFolder(_ url: URL) async throws {
        let (_, response) = try await session.data(for: request(url, "MKCOL"))
        _ = try checked(response)
    }

    func remove(_ item: DAVEntry) async throws {
        var operation = request(item.url, "DELETE")
        if let tag = item.etag { operation.setValue(tag, forHTTPHeaderField: "If-Match") }
        let (_, response) = try await session.data(for: operation)
        _ = try checked(response)
    }

    func move(_ item: DAVEntry, to target: URL) async throws {
        var operation = request(item.url, "MOVE")
        operation.setValue(target.absoluteString, forHTTPHeaderField: "Destination")
        operation.setValue("F", forHTTPHeaderField: "Overwrite")
        if let tag = item.etag { operation.setValue(tag, forHTTPHeaderField: "If-Match") }
        let (_, response) = try await session.data(for: operation)
        _ = try checked(response)
    }

    func directorySize(_ root: URL) async throws -> Int64 {
        var total: Int64 = 0
        var pending = [root]
        while let directory = pending.popLast() {
            try Task.checkCancellation()
            for entry in try await list(directory) {
                if entry.directory { pending.append(entry.url) }
                else if let size = entry.size { total = total.addingReportingOverflow(size).overflow ? Int64.max : total + size }
            }
        }
        return total
    }
}


private final class InteractiveDownload: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private typealias Payload = (URL?, URLResponse)
    private let trust: DAVSessionDelegate
    private let progress: @Sendable (Int64, Int64) -> Void
    private let lock = NSLock()
    private var task: URLSessionDataTask?
    private var cancelled = false
    private var continuation: CheckedContinuation<Payload, Error>?
    // These fields are only accessed by the serial delegate queue.
    private var savedFile: URL?
    private var output: FileHandle?
    private var saveError: Error?
    private var written: Int64 = 0
    private var expected: Int64 = 0
    private var rejectedResponse: URLResponse?
    private var lastUpdate: TimeInterval = 0

    init(trust: DAVSessionDelegate, progress: @escaping @Sendable (Int64, Int64) -> Void) {
        self.trust = trust
        self.progress = progress
    }

    func run(_ request: URLRequest) async throws -> (URL?, URLResponse) {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCredentialStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 45
        let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
        defer { session.finishTasksAndInvalidate() }
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                lock.withLock {
                    guard !cancelled else {
                        continuation.resume(throwing: CancellationError())
                        return
                    }
                    self.continuation = continuation
                    let task = session.dataTask(with: request)
                    task.priority = URLSessionTask.highPriority
                    self.task = task
                    task.resume()
                }
            }
        } onCancel: {
            let task = self.lock.withLock { self.cancelled = true; return self.task }
            task?.cancel()
        }
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        trust.urlSession(session, didReceive: challenge, completionHandler: completionHandler)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        trust.urlSession(session, didReceive: challenge, completionHandler: completionHandler)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
                    completionHandler: @escaping (URLSession.ResponseDisposition) -> Void) {
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            rejectedResponse = response
            completionHandler(.cancel)
            return
        }
        let target = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        do {
            guard FileManager.default.createFile(atPath: target.path, contents: nil) else {
                throw failure(tr("Không lưu được tệp tải xuống."))
            }
            savedFile = target
            output = try FileHandle(forWritingTo: target)
            expected = response.expectedContentLength
            completionHandler(.allow)
        } catch {
            saveError = error
            completionHandler(.cancel)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard let output, saveError == nil else { return }
        do {
            try output.write(contentsOf: data)
            written += Int64(data.count)
            let now = ProcessInfo.processInfo.systemUptime
            if now - lastUpdate >= 0.2 || written == expected {
                lastUpdate = now
                progress(written, expected)
            }
        } catch {
            saveError = error
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        let (pending, wasCancelled) = lock.withLock {
            let value = (continuation, cancelled)
            continuation = nil
            self.task = nil
            return value
        }
        do { try output?.close() }
        catch { saveError = saveError ?? error }
        output = nil
        if !wasCancelled, let rejectedResponse {
            pending?.resume(returning: (nil, rejectedResponse))
        } else if !wasCancelled, error == nil, saveError == nil, let savedFile, let response = task.response {
            progress(written, expected)
            pending?.resume(returning: (savedFile, response))
        } else {
            if let savedFile { try? FileManager.default.removeItem(at: savedFile) }
            pending?.resume(throwing: saveError ?? error ?? (wasCancelled ? CancellationError() : failure("Không lưu được tệp tải xuống.")))
        }
    }
}

final class TransferProgress: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    let report: @Sendable (Int64, Int64) -> Void
    private let trust: DAVSessionDelegate?

    init(trust: DAVSessionDelegate? = nil, _ report: @escaping @Sendable (Int64, Int64) -> Void) {
        self.trust = trust
        self.report = report
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        if let trust {
            trust.urlSession(session, didReceive: challenge, completionHandler: completionHandler)
        } else {
            completionHandler(.performDefaultHandling, nil)
        }
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask,
                    didWriteData bytesWritten: Int64, totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64) {
        report(totalBytesWritten, totalBytesExpectedToWrite)
    }

    func urlSession(_ session: URLSession, downloadTask: URLSessionDownloadTask, didFinishDownloadingTo location: URL) {}

    func urlSession(_ session: URLSession, task: URLSessionTask, didSendBodyData bytesSent: Int64,
                    totalBytesSent: Int64, totalBytesExpectedToSend: Int64) {
        report(totalBytesSent, totalBytesExpectedToSend)
    }
}
