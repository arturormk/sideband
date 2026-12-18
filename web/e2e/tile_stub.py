# A stand-in tile server for the e2e run: any /z/x/y.png is a small PNG. Each request is logged
# as "path user-agent", so the test can check that Sideband fetched each tile once, identified.
import base64, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==")
port, log = int(sys.argv[1]), sys.argv[2]


class Tiles(BaseHTTPRequestHandler):
    def do_GET(self):
        with open(log, "a") as f:
            f.write(f"{self.path} {self.headers.get('User-Agent', '')}\n")
        self.send_response(200)
        self.send_header("Content-Type", "image/png")
        self.send_header("Cache-Control", "max-age=604800")
        self.send_header("Content-Length", str(len(PNG)))
        self.end_headers()
        self.wfile.write(PNG)

    def log_message(self, *a):
        pass


ThreadingHTTPServer(("127.0.0.1", port), Tiles).serve_forever()
