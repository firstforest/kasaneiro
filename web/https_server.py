"""target/web-dist/ を 0.0.0.0 の https で配信する(trunk の TLS は macOS で自己署名証明書を扱えないため)。

使い方: python3 https_server.py <dist> <port> <cert.pem> <key.pem>
"""

import functools
import http.server
import ssl
import sys

dist, port, cert, key = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]


class Handler(http.server.SimpleHTTPRequestHandler):
    extensions_map = {
        **http.server.SimpleHTTPRequestHandler.extensions_map,
        ".wasm": "application/wasm",
        ".js": "text/javascript",
    }

    def end_headers(self):
        # trunk が作り直した wasm を古いキャッシュで読まないように
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, format, *args):
        pass


context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(cert, key)
server = http.server.ThreadingHTTPServer(("0.0.0.0", port), functools.partial(Handler, directory=dist))
server.socket = context.wrap_socket(server.socket, server_side=True)
server.serve_forever()
