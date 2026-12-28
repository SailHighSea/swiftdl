"""Local test server that limits speed *per connection*, like many real
servers and CDNs do. Lets you measure what multiple connections buy you and
test pause/resume without depending on the internet.

    python tools/throttle_server.py [--size-mb 64] [--rate-mb 2] [--port 8765]
        [--max-conns 4]    refuse more than 4 downloads at once with a 503
        [--slow-every 3]   every 3rd TCP connection crawls at --slow-kb KB/s,
                           like a flow stuck on a bad network path

Serves http://127.0.0.1:8765/test.bin (random bytes, fixed seed) with Range
support, and prints its SHA-256 so you can verify downloads.
"""

import argparse
import hashlib
import random
import re
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CHUNK = 64 * 1024


class Server(ThreadingHTTPServer):
    request_queue_size = 128

    def handle_error(self, request, client_address):
        # A client hanging up (its segment was stolen) is normal.
        if not isinstance(sys.exc_info()[1], ConnectionError):
            super().handle_error(request, client_address)


def make_handler(data: bytes, rate: int, max_conns: int = 0, slow_every: int = 0, slow_rate: int = 20 * 1024):
    lock = threading.Lock()
    count = {"tcp": 0, "active": 0}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def setup(self):
            super().setup()
            with lock:
                count["tcp"] += 1
                self.rate = slow_rate if slow_every and count["tcp"] % slow_every == 0 else rate

        def log_message(self, *args):
            pass

        def do_GET(self):
            if self.path == "/":
                # A page with a link, for testing browser-extension capture.
                page = b'<!doctype html><title>SwiftDL test</title><h1>SwiftDL test page</h1>' \
                       b'<p><a id="dl" href="/test.bin" style="font-size:40px">Download test.bin</a></p>'
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(page)))
                self.end_headers()
                self.wfile.write(page)
                return
            if self.path == "/video":
                # A page with a video player, for testing the extension's
                # "Download video" button and media detection.
                page = b'<!doctype html><title>Sample Clip 4K</title><h1>Video test page</h1>' \
                       b'<video src="/video.mp4" width="640" height="360" controls style="background:#000"></video>' \
                       b'<p><a id="dl" href="/test.bin">Download test.bin</a></p>'
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
                self.send_header("Content-Length", str(len(page)))
                self.end_headers()
                self.wfile.write(page)
                return
            if self.path not in ("/test.bin", "/video.mp4"):
                self.send_error(404)
                return
            with lock:
                refused = max_conns and count["active"] >= max_conns
                if not refused:
                    count["active"] += 1
            if refused:
                self.send_response(503)
                self.send_header("Retry-After", "2")
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
            try:
                self.send_file()
            except ConnectionError:
                self.close_connection = True  # client hung up; that's normal
            finally:
                with lock:
                    count["active"] -= 1

        def send_file(self):
            is_video = self.path == "/video.mp4"
            size = len(data)
            start, end = 0, size - 1
            m = re.fullmatch(r"bytes=(\d+)-(\d*)", self.headers.get("Range", ""))
            if m:
                start = int(m.group(1))
                end = min(int(m.group(2)), size - 1) if m.group(2) else size - 1
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{size}")
            else:
                self.send_response(200)
            if is_video:
                self.send_header("Content-Type", "video/mp4")
            else:
                self.send_header("Content-Type", "application/octet-stream")
                self.send_header("Content-Disposition", 'attachment; filename="test.bin"')
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(end - start + 1))
            self.send_header("ETag", '"test-v1"')
            self.end_headers()

            chunk = min(CHUNK, max(1024, self.rate // 10))
            began, sent, pos = time.monotonic(), 0, start
            while pos <= end:
                n = min(chunk, end - pos + 1)
                self.wfile.write(data[pos : pos + n])
                pos += n
                sent += n
                ahead = sent / self.rate - (time.monotonic() - began)
                if ahead > 0:
                    time.sleep(ahead)

    return Handler


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--size-mb", type=int, default=64)
    ap.add_argument("--rate-mb", type=float, default=2.0, help="per-connection limit, MB/s")
    ap.add_argument("--port", type=int, default=8765)
    ap.add_argument("--max-conns", type=int, default=0, help="refuse more downloads at once than this (0: no cap)")
    ap.add_argument("--slow-every", type=int, default=0, help="every Nth TCP connection crawls (0: none)")
    ap.add_argument("--slow-kb", type=int, default=20, help="speed of a crawling connection, KB/s")
    a = ap.parse_args()

    data = random.Random(42).randbytes(a.size_mb * 1024 * 1024)
    print(f"sha256 {hashlib.sha256(data).hexdigest()}", flush=True)
    print(f"serving http://127.0.0.1:{a.port}/test.bin  ({a.size_mb} MiB, {a.rate_mb} MB/s per connection)", flush=True)
    handler = make_handler(data, int(a.rate_mb * 1024 * 1024), a.max_conns, a.slow_every, a.slow_kb * 1024)
    Server(("127.0.0.1", a.port), handler).serve_forever()


if __name__ == "__main__":
    main()
