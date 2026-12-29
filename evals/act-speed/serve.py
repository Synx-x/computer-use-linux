"""Serve the eval page and append each page event to events.jsonl."""
import http.server, json, pathlib, sys
here = pathlib.Path(__file__).resolve().parent
log = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else here / "events.jsonl"
class H(http.server.SimpleHTTPRequestHandler):
    def __init__(s, *a, **k): super().__init__(*a, directory=str(here), **k)
    def log_message(s, *a): pass
    def do_POST(s):
        body = s.rfile.read(int(s.headers.get("Content-Length", 0)))
        with log.open("a") as f: f.write(body.decode() + "\n")
        s.send_response(204); s.end_headers()
http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1]) if len(sys.argv) > 1 else 8765), H).serve_forever()
