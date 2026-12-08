import base64
import http.server
import subprocess
import sys
import threading
import time


class Fixture(http.server.BaseHTTPRequestHandler):
    files = {"a.txt": (b"already here", 1), "z.txt": (b"later file", 1)}
    requested = {"a.txt": 0, "z.txt": 0}
    uploads = 0
    protocol_version = "HTTP/1.1"

    def reply(self, code, body=b"", **headers):
        self.send_response(code)
        self.send_header("Content-Length", str(len(body)))
        for name, value in headers.items():
            self.send_header(name, value)
        self.end_headers()
        self.wfile.write(body)

    def allowed(self):
        expected = "Basic " + base64.b64encode(b"fixture:test").decode()
        if self.headers.get("Authorization") == expected:
            return True
        self.reply(401)
        return False

    def log_message(self, *_):
        pass

    def do_PROPFIND(self):
        if not self.allowed():
            return
        self.rfile.read(int(self.headers.get("Content-Length", "0")))
        replies = []
        for name, (content, version) in sorted(self.files.items()):
            replies.append(
                f'<d:response><d:href>/documents/{name}</d:href><d:propstat><d:prop>'
                f'<d:resourcetype/><d:getcontentlength>{len(content)}</d:getcontentlength>'
                f'<d:getetag>"v{version}"</d:getetag></d:prop><d:status>HTTP/1.1 200 OK</d:status>'
                f'</d:propstat></d:response>'
            )
        self.reply(207, ('<d:multistatus xmlns:d="DAV:">' + "".join(replies) + '</d:multistatus>').encode())

    def do_GET(self):
        if not self.allowed():
            return
        if self.path == "/missing-preview":
            self.reply(404)
            return
        if self.path in {"/preview", "/preview-chunked"}:
            chunked = self.path.endswith("chunked")
            self.send_response(200)
            self.send_header("Transfer-Encoding" if chunked else "Content-Length", "chunked" if chunked else "524288")
            self.end_headers()
            for _ in range(8):
                data = b"z" * 65_536
                self.wfile.write(b"10000\r\n" + data + b"\r\n" if chunked else data)
                self.wfile.flush()
                time.sleep(0.14)
            if chunked:
                self.wfile.write(b"0\r\n\r\n")
            return
        name = self.path.split("/")[-1]
        self.requested[name] += 1
        if name == "z.txt" and self.requested[name] == 1:
            self.reply(503)
            return
        content, version = self.files[name]
        if self.headers.get("If-Match") != f'"v{version}"':
            self.reply(412)
        else:
            self.reply(200, content, ETag=f'"v{version}"')

    def do_PUT(self):
        if not self.allowed():
            return
        name = self.path.split("/")[-1]
        _, version = self.files[name]
        content = self.rfile.read(int(self.headers.get("Content-Length", "0")))
        if self.headers.get("If-Match") != f'"v{version}"':
            self.reply(412)
            return
        Fixture.uploads += 1
        self.files[name] = (content, version + 1)
        self.reply(204, ETag=f'"v{version + 1}"')


with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
    worker = threading.Thread(target=server.serve_forever, daemon=True)
    worker.start()
    try:
        subprocess.run([sys.argv[1], f"http://127.0.0.1:{server.server_port}/"], check=True, timeout=35)
        assert Fixture.requested == {"a.txt": 1, "z.txt": 2}, Fixture.requested
        assert Fixture.uploads == 1 and Fixture.files["a.txt"][0] == b"locally edit"
    finally:
        server.shutdown()
