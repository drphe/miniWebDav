"""Exercise the packaged server with temporary books. Run with Python 3 and curl."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import sqlite3
import subprocess
import tempfile
import time
from urllib.error import HTTPError
from urllib.parse import quote, urlencode
from urllib.request import Request, urlopen
from zipfile import ZIP_DEFLATED, ZipFile


def pdf():
    chunks = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 320 240] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        b"<< /Length 45 >>\nstream\nBT /F1 14 Tf 50 80 Td (EbookServer sample) Tj ET\nendstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    result = bytearray(b"%PDF-1.4\n")
    offsets = [0]
    for i, chunk in enumerate(chunks, 1):
        offsets.append(len(result))
        result += f"{i} 0 obj\n".encode() + chunk + b"\nendobj\n"
    xref = len(result)
    result += b"xref\n0 6\n0000000000 65535 f \n"
    for offset in offsets[1:]:
        result += f"{offset:010} 00000 n \n".encode()
    result += f"trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    return bytes(result)


def request(url, data=None, headers=None, method=None):
    req = Request(url, data=data, headers=headers or {}, method=method)
    try:
        with urlopen(req, timeout=8) as res:
            return res.status, res.headers, res.read()
    except HTTPError as error:
        return error.code, error.headers, error.read()


class Server:
    def __init__(self, bin_path, web, settings, log):
        self.log = log
        self.process = subprocess.Popen(
            [str(bin_path), "--config", str(settings), "--web", str(web)],
            stdout=log.open("wb"), stderr=subprocess.STDOUT,
        )

    def __enter__(self):
        try:
            for _ in range(150):
                match = re.search(r"http://127\.0\.0\.1:\d+", self.log.read_text(errors="replace"))
                if match:
                    return match.group(0)
                assert self.process.poll() is None, self.log.read_text(errors="replace")
                time.sleep(0.08)
            raise TimeoutError(self.log.read_text(errors="replace"))
        except BaseException:
            self.process.kill()
            self.process.wait()
            raise

    def __exit__(self, *_):
        if os.name == "nt":
            self.process.terminate()
        else:
            self.process.send_signal(signal.SIGINT)
        try:
            self.process.wait(timeout=12)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def run(bin_path, web):
    with tempfile.TemporaryDirectory(prefix="ebookserver-smoke-") as scratch:
        scratch = Path(scratch)
        a, b, settings = [scratch / name for name in ("library A", "library B", "settings.json")]
        source = {
            "listen": "127.0.0.1:0",
            "open_browser": False,
            "libraries": [{"id": "A", "name": "Tủ A", "path": str(a)}, {"id": "B", "name": "Tủ B", "path": str(b)}],
        }
        settings.write_text(json.dumps(source), encoding="utf-8")
        name = "Điện toán.pdf"
        relative = "Sách/" + name
        sample = pdf()
        for root in (a, b):
            (root / "Sách").mkdir(parents=True)
            (root / relative).write_bytes(sample)
        for index in range(70):
            (a / "Sách" / f"Trang thử {index:04}.pdf").write_bytes(sample)
        legacy_id = hashlib.md5(relative.lower().encode()).hexdigest()[:16]
        old_db = a / ".EbookServerData" / "ebook_index.db"
        old_db.parent.mkdir()
        with sqlite3.connect(old_db) as conn:
            conn.execute("CREATE TABLE books(id TEXT PRIMARY KEY, author TEXT, download_count INTEGER)")
            conn.execute("INSERT INTO books VALUES (?,?,?)", (legacy_id, "Tác giả cũ", 37))
        conn.close()
        with ZipFile(b / "Gói thử.zip", "w", ZIP_DEFLATED) as zip_file:
            zip_file.writestr("Chương 1/" + name, sample)
            zip_file.writestr("../outside.txt", "must not appear")
        with ZipFile(b / "Sách mẫu.epub", "w", ZIP_DEFLATED) as zip_file:
            zip_file.writestr("META-INF/container.xml", '<container><rootfile full-path="OPS/book.opf"/></container>')
            zip_file.writestr("OPS/book.opf",
                '<package xmlns:dc="http://purl.org/dc/elements/1.1/"><metadata><dc:creator>Tác giả EPUB</dc:creator></metadata>'
                '<manifest><item id="cover" href="cover.png" media-type="image/png" properties="cover-image"/></manifest></package>')
            zip_file.writestr("OPS/cover.png", bytes.fromhex(
                "89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489"
                "0000000d49444154789c63606060f80f00010401005fe5c34b0000000049454e44ae426082"))

        with Server(bin_path, web, settings, scratch / "server.log") as url:
            def api(path, **kwargs):
                status, _, data = request(url + path, **kwargs)
                assert status == 200, (path, status, data.decode(errors="replace"))
                return json.loads(data)
            for _ in range(100):
                result = api("/api/system/status")
                if not result["is_processing"]:
                    assert result["error"] is None, (result, (scratch / "server.log").read_text())
                    break
                time.sleep(0.08)
            else:
                raise TimeoutError("Initial indexing did not finish")
            assert api("/api/folders")["folders"] == ["Tủ A", "Tủ B"]
            pages = api("/api/folders?" + urlencode({"path": "Tủ A/Sách", "page": 2}))
            assert pages["total_books"] == 71 and len(pages["books"]) == 24
            matches = api("/api/books?" + urlencode({"q": "dien toan", "sort": "relevance"}))
            assert matches["total"] == 2
            first, second = matches["books"]
            if first["folder"].startswith("Tủ B"):
                first, second = second, first
            assert first["id"] != second["id"]
            assert first["author"] == "Tác giả cũ" and first["download_count"] == 37
            assert request(url + "/download/" + legacy_id)[0] == 404
            assert request(url + "/read/" + first["id"])[0] == 200
            status, headers, body = request(url + "/read/" + first["id"] + "?raw=true", headers={"Range": "bytes=0-7"})
            assert status == 206 and body == sample[:8] and headers["Accept-Ranges"] == "bytes"
            assert request(url + "/Items/" + second["id"] + "/Download", method="HEAD")[2] == b""

            zip_found = api("/api/books?" + urlencode({"q": "goi thu"}))["books"][0]["id"]
            zip_list = api("/api/archive/" + zip_found + "/list")
            assert len(zip_list["files"]) == 1
            member = quote(zip_list["files"][0]["original_path"])
            assert request(url + f"/api/archive/{zip_found}/file?filepath={member}&action=read")[2] == sample
            assert request(url + f"/api/archive/{zip_found}/file?filepath=../outside.txt")[0] == 400
            for _ in range(100):
                epub = api("/api/books?" + urlencode({"q": "sach mau"}))["books"][0]
                if epub["has_cover"]:
                    break
                time.sleep(0.08)
            assert epub["author"] == "Tác giả EPUB"
            assert request(url + "/cover/" + epub["id"])[1]["Content-Type"] == "image/png"

            edited = subprocess.check_output([
                "curl", "-fsS", "-F", "filename=Điện toán sửa", "-F", "title=Điện toán mới",
                "-F", "author=Tác giả mới", url + "/api/save/" + first["id"],
            ])
            assert json.loads(edited)["new_id"] == first["id"]
            assert (a / "Sách" / "Điện toán sửa.pdf").exists()
            books = api("/api/books?" + urlencode({"q": "dien toan moi"}))["books"]
            assert len(books) == 1 and books[0]["author"] == "Tác giả mới"

            upload = scratch / "Bản tải lên.pdf"
            upload.write_bytes(sample)
            command = ["curl", "-fsS", "-F", f"file=@{upload}", url + "/api/upload_single"]
            result = json.loads(subprocess.check_output(command))
            assert result["status"] == "success" and (a / "Upload" / upload.name).read_bytes() == sample
            assert json.loads(subprocess.check_output(command))["status"] == "duplicate"
            assert api("/api/admin/index", data=b"", method="POST")["success"]
            assert api("/api/books?" + urlencode({"q": "dien toan"}))["total"] == 2
            assert request(url + "/api/delete/" + result["book_id"], method="DELETE")[0] == 200
            assert not (a / "Upload" / upload.name).exists()
            assert list((a / ".EbookServerData" / "rust-trash").glob("*.pdf"))
            assert request(url + "/api/admin/index", data=b"", headers={"Origin":"https://example.com"})[0] == 403

        source["password"] = "EbookTest-2026!"
        settings.write_text(json.dumps(source), encoding="utf-8")
        with Server(bin_path, web, settings, scratch / "password.log") as url:
            assert b'method="post"' in request(url + "/")[2]
            assert request(url + "/api/books")[0] == 401
            status, headers, _ = request(url + "/set-password", data=urlencode({"p": source["password"]}).encode())
            # urllib follows the redirect without retaining cookies. Inspect the first response below instead.
            assert status == 200
            from http.client import HTTPConnection
            address = url.split("://")[1]
            conn = HTTPConnection(address, timeout=5)
            conn.request("POST", "/set-password", urlencode({"p":source["password"]}),
                         {"Content-Type":"application/x-www-form-urlencoded"})
            login = conn.getresponse()
            assert login.status == 303
            cookie = login.getheader("Set-Cookie").split(";")[0]
            login.read()
            conn.close()
            status, _, data = request(url + "/api/books?" + urlencode({"q":"dien toan moi"}), headers={"Cookie":cookie})
            assert status == 200 and json.loads(data)["total"] == 1
    print("OK: legacy SQLite, multi-library FTS, pagination, ranges, ZIP, EPUB image, rename, upload, scan, trash and password")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--web", type=Path, default=Path(__file__).resolve().parents[1] / "web")
    args = parser.parse_args()
    run(args.binary.resolve(), args.web.resolve())
