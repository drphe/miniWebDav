import CryptoKit
import Foundation
import Security

struct Account: Codable {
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

    static func load() -> Account? {
        var search = query
        search[kSecReturnData as String] = true
        var result: CFTypeRef?
        guard SecItemCopyMatching(search as CFDictionary, &result) == errSecSuccess,
              let data = result as? Data else { return nil }
        return try? JSONDecoder().decode(Account.self, from: data)
    }

    static func save(_ account: Account) throws {
        let bytes = try JSONEncoder().encode(account)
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

    static func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else {
            throw failure("Không xóa được tài khoản khỏi Keychain (\(status)).")
        }
    }
}

func failure(_ message: String) -> NSError {
    NSError(domain: "TranferIt", code: 1, userInfo: [NSLocalizedDescriptionKey: message])
}

private final class DAVSessionDelegate: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    let home: URL
    let anchor: SecCertificate?

    init(_ account: Account) {
        home = account.url
        anchor = account.certificate.flatMap { SecCertificateCreateWithData(nil, $0 as CFData) }
    }

    func urlSession(_ session: URLSession, didReceive challenge: URLAuthenticationChallenge,
                    completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let space = challenge.protectionSpace
        guard space.authenticationMethod == NSURLAuthenticationMethodServerTrust,
              space.host.caseInsensitiveCompare(home.host ?? "") == .orderedSame,
              space.port == (home.port ?? 443), let trust = space.serverTrust, let anchor
        else { completionHandler(.performDefaultHandling, nil); return }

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
}

private final class DAVListing: NSObject, XMLParserDelegate {
    struct Resource {
        var href = ""
        var isFolder = false
        var etag: String?
    }

    var resources: [Resource] = []
    private var resource: Resource?
    private var field = ""
    private var value = ""
    private var successfulProperties = false
    private var candidateETag: String?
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
            candidateFolder = false
        case "collection" where readingProperties: candidateFolder = true
        case "href" where !readingProperties, "getetag" where readingProperties, "status" where readingProperties:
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
            case "status": successfulProperties = text.split(separator: " ").dropFirst().first == "200"
            default: break
            }
            field = ""
        }
        if elementName == "propstat" {
            if successfulProperties {
                if candidateFolder { resource?.isFolder = true }
                if let candidateETag { resource?.etag = candidateETag }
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

    init(_ account: Account) {
        self.account = account
        let configuration = URLSessionConfiguration.ephemeral
        configuration.urlCredentialStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.timeoutIntervalForRequest = 20
        session = URLSession(configuration: configuration, delegate: DAVSessionDelegate(account), delegateQueue: nil)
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
        let url = account.url.appendingPathComponent(".tranferit-sync", isDirectory: true)
        let (data, response) = try await session.data(for: request(url, "GET"))
        if (response as? HTTPURLResponse)?.statusCode == 404 { return [] }
        _ = try checked(response)
        return try JSONDecoder().decode([String].self, from: data).filter {
            !$0.isEmpty && $0.utf8.allSatisfy { (97...122).contains($0) || (48...57).contains($0) || $0 == 45 || $0 == 95 }
        }
    }

    func list(_ folder: URL) async throws -> [DAVEntry] {
        var query = request(folder, "PROPFIND")
        query.setValue("1", forHTTPHeaderField: "Depth")
        query.setValue("application/xml; charset=utf-8", forHTTPHeaderField: "Content-Type")
        query.httpBody = Data("<d:propfind xmlns:d=\"DAV:\"><d:prop><d:resourcetype/><d:getetag/></d:prop></d:propfind>".utf8)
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
                                    name: name, directory: resource.isFolder, etag: resource.etag))
        }
        return entries.sorted {
            if $0.directory != $1.directory { return $0.directory }
            return $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
    }

    func download(_ url: URL, etag: String? = nil) async throws -> URL {
        var download = request(url, "GET")
        if let etag { download.setValue(etag, forHTTPHeaderField: "If-Match") }
        let (file, response) = try await session.download(for: download)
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
}
