"""An HTTPS server on 127.0.0.1 that asks for a client certificate, one port for each driver.

Writes the ports to <folder>/ports, and each request to <folder>/requests as "<driver> <client name> <method> <path>".
"""

import http.server
import json
import os
import ssl
import sys
import threading

FOLDER = sys.argv[1]
DRIVERS = ["Elasticsearch", "InfluxDB", "SurrealDB", "Typesense", "Weaviate"]
LOG = open(os.path.join(FOLDER, "requests"), "a", buffering=1)
REPLIES = {
    ("Elasticsearch", "/"): {"version": {"number": "8.17.0"}},
    ("Elasticsearch", "/refused/_bulk"): {
        "errors": True,
        "items": [{"index": {"_index": "refused", "_id": "1", "status": 400,
                             "error": {"type": "document_parsing_exception", "reason": "failed to parse field [total]"}}}],
    },
    ("Typesense", "/debug"): {"version": "27.1", "state": 1},
    ("Weaviate", "/v1/meta"): {"version": "1.27.0"},
    ("Weaviate", "/v1/schema"): {"classes": []},
}


def handler(driver):
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def answer(self):
            body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
            subject = dict(pair for part in self.connection.getpeercert()["subject"] for pair in part)
            LOG.write(f"{driver} {subject['commonName']} {self.command} {self.path}\n")
            status, reply = 200, REPLIES.get((driver, self.path), {})
            # BulkRequestParser and MultiSearchRequest in Elasticsearch refuse the body this way.
            if self.path.split("?")[0].endswith(("/_bulk", "/_msearch")) and not body.endswith(b"\n"):
                reason = "The bulk request must be terminated by a newline [\\n]"
                status, reply = 400, {"error": {"type": "illegal_argument_exception", "reason": reason}}
            data = b"surrealdb-2.1.0" if self.path == "/version" else json.dumps(reply).encode()
            self.send_response(status)
            self.send_header("X-Influxdb-Version", "v2.7.0")
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)

        do_GET = do_POST = do_HEAD = answer

        def log_message(self, *arguments):
            pass

    return Handler


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True

    def handle_error(self, request, client_address):
        pass


context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
context.load_cert_chain(os.path.join(FOLDER, "server.pem"), os.path.join(FOLDER, "server.key"))
context.load_verify_locations(os.path.join(FOLDER, "ca.pem"))
context.verify_mode = ssl.CERT_REQUIRED

ports = {}
for name in DRIVERS:
    server = Server(("127.0.0.1", 0), handler(name))
    # The handshake runs in the request's own thread, so a refused one doesn't stop the server.
    server.socket = context.wrap_socket(server.socket, server_side=True, do_handshake_on_connect=False)
    ports[name] = server.server_address[1]
    threading.Thread(target=server.serve_forever, daemon=True).start()

with open(os.path.join(FOLDER, "ports.part"), "w") as file:
    file.writelines(f"{name} {port}\n" for name, port in ports.items())
os.rename(os.path.join(FOLDER, "ports.part"), os.path.join(FOLDER, "ports"))
threading.Event().wait()
