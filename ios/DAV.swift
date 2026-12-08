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
        else { throw failure("Nhập URL gốc của TranferIt, ví dụ http://192.168.1.10:8080.") }
        parts?.scheme = scheme
        parts?.path = "/"
        guard let url = parts?.url, (1...65535).contains(url.port ?? 443) else {
            throw failure("Địa chỉ hoặc cổng máy chủ không hợp lệ.")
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

func failure(_ message: String) -> NSError {
    NSError(domain: "TranferIt", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
}

final class DAVSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    let home: URL
    let anchor: SecCertificate?
    private let certificateDownload: Bool

    init(_ account: Account) {
        home = account.url
        anchor = account.certificate.flatMap { SecCertificateCreateWithData(nil, $0 as CFData) }
        certificateDownload = false
    }

    init(certificateHost: URL) {
        home = certificateHost
        anchor = nil
        certificateDownload = true
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              space.host.caseInsensitiveCompare(home.host ?? "") == .orderedSame,
              space.port == (home.port ?? 443), let trust = space.serverTrust
        else { completionHandler(.performDefaultHandling, nil); return }
        // This session only fetches public certificate bytes, without account credentials.
        // An explicit fingerprint confirmation is required before the CA is used for login.
        if certificateDownload {
            completionHandler(.useCredential, URLCredential(trust: trust))
            return
        }
        guard let anchor else { completionHandler(.performDefaultHandling, nil); return }

        // Require the authenticated server name/IP to match, even when using an imported CA.
        let policy = SecPolicyCreateSSL(true, space.host as CFString)
        guard SecTrustSetPolicies(trust, policy) == errSecSuccess,
              SecTrustSetAnchorCertificates(trust, [anchor] as CFArray) == errSecSuccess,
              SecTrustSetAnchorCertificatesOnly(trust, true) == errSecSuccess,
              SecTrustEvaluateWithError(trust, nil)
        else { completionHandler(.rejectProtectionSpace, nil); return }
        completionHandler(.useCredential, URLCredential(trust: trust))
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

    static func download(from host: URL, setupPort: Int? = nil) async throws -> Self {
        guard host.scheme == "https" else { throw failure("Nhập địa chỉ HTTPS để tải chứng chỉ.") }
        if setupPort == nil, let data = try? await fetch(host, bootstrap: true) {
            return Self(host: host, data: data)
        }
        var setup = URLComponents(url: host, resolvingAgainstBaseURL: false)
        setup?.scheme = "http"
        let port = host.port ?? 443
        setup?.port = setupPort ?? (port == 65535 ? port - 1 : port + 1)
        guard let url = setup?.url else { throw failure("Địa chỉ cài chứng chỉ không hợp lệ.") }
        do {
            return Self(host: host, data: try await fetch(url, bootstrap: false))
        } catch {
            throw failure("Không tải được CA. Kiểm tra cùng Wi-Fi, tường lửa và nhập cổng từ dòng Trang cài chứng chỉ trong TranferIt Windows.")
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
              http.mimeType == "application/x-x509-ca-cert" else { throw failure("Máy chủ chưa cung cấp CA.") }
        var data = Data()
        for try await byte in stream {
            guard data.count < 65536 else { throw failure("Tệp chứng chỉ vượt giới hạn.") }
            data.append(byte)
        }
        guard SecCertificateCreateWithData(nil, data as CFData) != nil else { throw failure("Chứng chỉ không hợp lệ.") }
        return data
    }
}

private final class DAVListing: NSObject, XMLParserDelegate {
    struct Resource {
        var href = ""
        var isFolder = false
        var etag: String?
        var size: Int64?
    }

    var resources: [Resource] = []
    private var resource: Resource?
    private var field = ""
    private var value = ""
    private var successfulProperties = false
    private var candidateETag: String?
    private var candidateSize: Int64?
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
            candidateFolder = false
        case "collection" where readingProperties: candidateFolder = true
        case "href" where !readingProperties, "getetag" where readingProperties,
             "getcontentlength" where readingProperties, "status" where readingProperties:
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
    let baseURL: URL
    private let session: URLSession

    init(_ account: Account, wifiOnly: Bool = false, endpoint: URL? = nil) {
        self.account = account
        baseURL = endpoint ?? account.url
        var connection = account
        if let endpoint, endpoint != account.url {
            connection.url = endpoint
            connection.certificate = nil
        }
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCredentialStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 20
        configuration.allowsCellularAccess = !wifiOnly
        configuration.allowsExpensiveNetworkAccess = !wifiOnly
        session = URLSession(configuration: configuration, delegate: DAVSessionDelegate(connection), delegateQueue: nil)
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
        guard let http = response as? HTTPURLResponse else { throw failure("Phản hồi máy chủ không hợp lệ.") }
        guard accepts.contains(http.statusCode) else {
            switch http.statusCode {
            case 401: throw failure("Tên đăng nhập hoặc mật khẩu không đúng.")
            case 403, 405: throw failure("Máy chủ từ chối thao tác WebDAV (HTTP \(http.statusCode)). Hãy kiểm tra quyền thư mục và địa chỉ LAN.")
            case 412: throw failure("Tệp đã thay đổi trong lúc đồng bộ. Hãy làm mới và thử lại.")
            default: throw failure("Máy chủ trả về HTTP \(http.statusCode).")
            }
        }
        return http
    }

    func syncShares() async throws -> [String] {
        let url = baseURL.appendingPathComponent(".tranferit-sync", isDirectory: true)
        let (data, response) = try await session.data(for: request(url, "GET"))
        if (response as? HTTPURLResponse)?.statusCode == 404 { return [] }
        _ = try checked(response)
        return try JSONDecoder().decode([String].self, from: data).filter {
            !$0.isEmpty && $0.utf8.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95 }
        }
    }

    func sharedFolders() async throws -> [SharedFolder] {
        let url = baseURL.appendingPathComponent(".tranferit-shares", isDirectory: true)
        let (data, response) = try await session.data(for: request(url, "GET"))
        if (response as? HTTPURLResponse)?.statusCode == 404 { return [] }
        _ = try checked(response)
        return try JSONDecoder().decode([SharedFolder].self, from: data)
    }

    func list(_ folder: URL) async throws -> [DAVEntry] {
        var query = request(folder, "PROPFIND")
        query.setValue("1", forHTTPHeaderField: "Depth")
        query.setValue("application/xml; charset=utf-8", forHTTPHeaderField: "Content-Type")
        query.httpBody = Data("<d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/><d:getetag/><d:getcontentlength/></d:prop></d:propfind>".utf8)
        let (data, response) = try await session.data(for: query)
        _ = try checked(response, accepts: 207..<208)
        let listing = DAVListing()
        let parser = XMLParser(data: data)
        parser.shouldProcessNamespaces = true
        parser.externalEntityResolvingPolicy = .never
        parser.delegate = listing
        guard parser.parse(), listing.multistatus else { throw failure("Danh sách WebDAV không hợp lệ.") }
        var entries: [DAVEntry] = []
        let parent = URLComponents(url: folder, resolvingAgainstBaseURL: true)!
        let prefix = parent.percentEncodedPath.hasSuffix("/") ? parent.percentEncodedPath : parent.percentEncodedPath + "/"
        for resource in listing.resources {
            // A response can identify a file, but cannot authorize another host or folder.
            guard let resolved = URL(string: resource.href, relativeTo: folder)?.absoluteURL,
                  let target = URLComponents(url: resolved, resolvingAgainstBaseURL: true),
                  target.host == parent.host, target.scheme == parent.scheme, target.port == parent.port,
                  target.user == nil, target.password == nil, target.query == nil, target.fragment == nil,
                  target.percentEncodedPath.hasPrefix(prefix)
            else { continue }
            let raw = String(target.percentEncodedPath.dropFirst(prefix.count))
            let child = raw.hasSuffix("/") ? String(raw.dropLast()) : raw
            guard let name = child.removingPercentEncoding, !name.isEmpty, name != ".", name != "..",
                  !name.contains("/"), !name.contains("\\"), !name.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains)
            else { continue }
            entries.append(DAVEntry(url: folder.appendingPathComponent(name, isDirectory: resource.isFolder),
                                    name: name, directory: resource.isFolder, etag: resource.etag, size: resource.size))
        }
        return entries.sorted {
            if $0.directory != $1.directory { return $0.directory }
            return $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
    }

    func download(_ url: URL, etag: String? = nil, progress: TransferProgress? = nil) async throws -> URL {
        var download = request(url, "GET")
        if let etag { download.setValue(etag, forHTTPHeaderField: "If-Match") }
        let (file, response) = try await session.download(for: download, delegate: progress)
        do {
            _ = try checked(response, accepts: 200..<201)
            return file
        } catch {
            try? FileManager.default.removeItem(at: file)
            throw error
        }
    }

    func upload(_ file: URL, to url: URL, etag: String? = nil) async throws -> String? {
        var upload = request(url, "PUT")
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


final class TransferProgress: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
    let report: @Sendable (Int64, Int64) -> Void
    init(_ report: @escaping @Sendable (Int64, Int64) -> Void) { self.report = report }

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
