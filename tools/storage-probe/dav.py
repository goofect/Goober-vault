"""Minimal class-2 WebDAV server (stdlib only) for a local mount_webdav probe.

Usage: python3 -I tools/storage-probe/dav.py <root-dir> <port> (run.sh does this)
Serves <root-dir> on 127.0.0.1 only. Locks are accepted but not enforced.
"""
import email.utils
import os
import shutil
import sys
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import quote, unquote, urlparse
from xml.sax.saxutils import escape

ROOT = os.path.realpath(sys.argv[1])
PORT = int(sys.argv[2])


def local(path):
    rel = unquote(urlparse(path).path).lstrip("/")
    full = os.path.realpath(os.path.join(ROOT, rel))
    if full != ROOT and not full.startswith(ROOT + os.sep):
        return None
    return full


def props(full, href):
    st = os.stat(full)
    is_dir = os.path.isdir(full)
    modified = email.utils.formatdate(st.st_mtime, usegmt=True)
    rtype = "<D:collection/>" if is_dir else ""
    length = "" if is_dir else f"<D:getcontentlength>{st.st_size}</D:getcontentlength>"
    ctype = "" if is_dir else "<D:getcontenttype>application/octet-stream</D:getcontenttype>"
    return (
        f"<D:response><D:href>{escape(href)}</D:href><D:propstat><D:prop>"
        f"<D:resourcetype>{rtype}</D:resourcetype>{length}{ctype}"
        f"<D:getlastmodified>{modified}</D:getlastmodified>"
        f'<D:getetag>"{st.st_ino}-{st.st_mtime_ns}-{st.st_size}"</D:getetag>'
        f"<D:supportedlock><D:lockentry><D:lockscope><D:exclusive/></D:lockscope>"
        f"<D:locktype><D:write/></D:locktype></D:lockentry></D:supportedlock>"
        f"</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    )


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def reply(self, code, body=b"", headers=None):
        self.send_response(code)
        for key, value in (headers or {}).items():
            self.send_header(key, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body and self.command != "HEAD":
            self.wfile.write(body)

    def body(self):
        if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
            data = b""
            while True:
                size = int(self.rfile.readline().strip().split(b";")[0], 16)
                if size == 0:
                    self.rfile.readline()
                    return data
                data += self.rfile.read(size)
                self.rfile.readline()
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def do_OPTIONS(self):
        self.body()
        self.reply(200, headers={
            "DAV": "1, 2",
            "Allow": "OPTIONS, GET, HEAD, PUT, DELETE, MKCOL, PROPFIND, PROPPATCH, MOVE, LOCK, UNLOCK",
        })

    def do_PROPFIND(self):
        self.body()
        full = local(self.path)
        if full is None or not os.path.exists(full):
            return self.reply(404)
        base = urlparse(self.path).path
        parts = [props(full, base)]
        if os.path.isdir(full) and self.headers.get("Depth", "1") != "0":
            prefix = base if base.endswith("/") else base + "/"
            for name in sorted(os.listdir(full)):
                child = os.path.join(full, name)
                href = prefix + quote(name) + ("/" if os.path.isdir(child) else "")
                parts.append(props(child, href))
        xml = '<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">' + "".join(parts) + "</D:multistatus>"
        self.reply(207, xml.encode(), {"Content-Type": 'application/xml; charset="utf-8"'})

    def do_PROPPATCH(self):
        self.body()
        full = local(self.path)
        if full is None or not os.path.exists(full):
            return self.reply(404)
        xml = (f'<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:"><D:response>'
               f"<D:href>{escape(urlparse(self.path).path)}</D:href><D:propstat><D:prop/>"
               f"<D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response></D:multistatus>")
        self.reply(207, xml.encode(), {"Content-Type": 'application/xml; charset="utf-8"'})

    def do_GET(self):
        full = local(self.path)
        if full is None or not os.path.isfile(full):
            return self.reply(404)
        with open(full, "rb") as handle:
            self.reply(200, handle.read(), {"Content-Type": "application/octet-stream"})

    do_HEAD = do_GET

    def do_PUT(self):
        data = self.body()
        full = local(self.path)
        if full is None or not os.path.isdir(os.path.dirname(full)):
            return self.reply(409)
        existed = os.path.exists(full)
        with open(full, "wb") as handle:
            handle.write(data)
        self.reply(204 if existed else 201)

    def do_MKCOL(self):
        self.body()
        full = local(self.path)
        if full is None or os.path.exists(full):
            return self.reply(405)
        try:
            os.mkdir(full)
        except FileNotFoundError:
            return self.reply(409)
        self.reply(201)

    def do_DELETE(self):
        self.body()
        full = local(self.path)
        if full is None or full == ROOT or not os.path.exists(full):
            return self.reply(404)
        if os.path.isdir(full):
            shutil.rmtree(full)
        else:
            os.remove(full)
        self.reply(204)

    def do_MOVE(self):
        self.body()
        source = local(self.path)
        target = local(self.headers.get("Destination", ""))
        if source is None or target is None or not os.path.exists(source):
            return self.reply(404)
        existed = os.path.exists(target)
        if existed and self.headers.get("Overwrite", "T") == "F":
            return self.reply(412)
        os.replace(source, target)
        self.reply(204 if existed else 201)

    def do_LOCK(self):
        self.body()
        full = local(self.path)
        if full is None:
            return self.reply(404)
        created = False
        if not os.path.exists(full):
            if not os.path.isdir(os.path.dirname(full)):
                return self.reply(409)
            open(full, "wb").close()
            created = True
        token = self.headers.get("If", "").strip("()<> ") or f"opaquelocktoken:{uuid.uuid4()}"
        xml = (f'<?xml version="1.0" encoding="utf-8"?><D:prop xmlns:D="DAV:"><D:lockdiscovery><D:activelock>'
               f"<D:locktype><D:write/></D:locktype><D:lockscope><D:exclusive/></D:lockscope>"
               f"<D:depth>0</D:depth><D:timeout>Second-600</D:timeout>"
               f"<D:locktoken><D:href>{token}</D:href></D:locktoken></D:activelock></D:lockdiscovery></D:prop>")
        self.reply(201 if created else 200, xml.encode(),
                   {"Content-Type": 'application/xml; charset="utf-8"', "Lock-Token": f"<{token}>"})

    def do_UNLOCK(self):
        self.body()
        self.reply(204)


ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
