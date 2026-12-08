import Foundation

@main
struct DAVListingChecks {
    static func main() throws {
        let folder = URL(string: "https://nas.example/music/O'Brien%20%5BLive%5D/")!
        let responses = [
            response("/music/O%27Brien%20%5BLive%5D/"),
            response("/music/O%27Brien%20%5BLive%5D/Vietnam%20%E1%BA%A2nh.flac", file: true),
            response("https://NAS.EXAMPLE:443/music/O%27Brien%20%5BLive%5D/Disc%201/"),
            response("100%25%20Live%20%23%201.flac", file: true),
            response("O%27Brien.flac", file: true),
            response("/music/O%27Brien%20%5BLive%5D/Vietnam%20%E1%BA%A2nh.flac", file: true),
            response("https://nas.example:444/music/O%27Brien%20%5BLive%5D/Wrong-port/"),
            response("https://other.example/music/O%27Brien%20%5BLive%5D/Other-host/"),
            response("/music/O%27Brien%20%5BLive%5D/Disc%201/nested.flac", file: true),
            response("/music/O%27Brien%20%5BLive%5D/unsafe%2Fname", file: true),
            response("/music/O%27Brien%20%5BLive%5D%20sibling/excluded.flac", file: true),
        ]
        let xml = "<d:multistatus xmlns:d=\"DAV:\">" + responses.joined() + "</d:multistatus>"
        let entries = try DAV.directoryEntries(Data(xml.utf8), in: folder)
        let required = Set(["Vietnam Ảnh.flac", "Disc 1", "100% Live # 1.flac", "O'Brien.flac"])
        guard entries.count == required.count, Set(entries.map(\.name)) == required,
              entries.first?.name == "Disc 1", entries.first?.directory == true else {
            throw failure("Unexpected listing: " + entries.map(\.name).joined(separator: ", "))
        }
        let modified = Date(timeIntervalSince1970: 1_728_640_800)
        guard entries.first?.modified == nil,
              entries.filter({ !$0.directory }).allSatisfy({
                  $0.size == 7 && $0.etag == "\"test\"" && $0.modified == modified
              }) else {
            throw failure("Missing file metadata.")
        }
        try checkCertificateReuse()
        print("WebDAV listing: decoded parent paths, relative URLs, default ports, metadata, and scope verified.")
    }

    private static func checkCertificateReuse() throws {
        let suite = "tranferit-cert-check-" + UUID().uuidString
        let defaults = UserDefaults(suiteName: suite)!
        defer { defaults.removePersistentDomain(forName: suite) }
        let saved = Account(url: URL(string: "https://pc.local:8080/")!, user: "fixture", password: "", certificate: Data([1]))
        let address = URL(string: "https://192.168.1.30:8080/")!
        let otherPort = URL(string: "https://192.168.1.30:8081/")!
        guard LocalCertificate.savedAnchors(for: address, accounts: [saved], defaults: defaults) == [Data([1])] else {
            throw failure("QR did not reuse the CA of an account saved under a hostname.")
        }
        LocalCertificate(host: address, data: Data([2])).saveForQRConnections(defaults: defaults)
        guard LocalCertificate.savedAnchors(for: address, accounts: [saved], defaults: defaults) == [Data([2])],
              LocalCertificate.savedAnchors(for: otherPort, accounts: [saved], defaults: defaults) == [Data([1])] else {
            throw failure("The QR CA should override the account CA only for the same address and port.")
        }
    }

    private static func response(_ href: String, file: Bool = false) -> String {
        let properties = file
            ? "<d:resourcetype/><d:getetag>\"test\"</d:getetag><d:getcontentlength>7</d:getcontentlength><d:getlastmodified>Fri, 11 Oct 2024 10:00:00 GMT</d:getlastmodified>"
            : "<d:resourcetype><d:collection/></d:resourcetype>"
        return "<d:response><d:href>" + href + "</d:href><d:propstat><d:prop>" +
            properties + "</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    }
}
