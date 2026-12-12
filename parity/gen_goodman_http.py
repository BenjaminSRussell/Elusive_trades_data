"""Golden for Goodman live HTTP path from the original Python (73e40cd). Usage: python gen_goodman_http.py <out.json>"""
import json, os, sys, threading, tempfile
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlparse, parse_qs
sys.path.insert(0, os.getcwd())
os.environ["ACQUISITION_MODE"] = "live"
os.environ["VENDOR_RPM"] = "100000"
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do_GET(self):
        u = urlparse(self.path); pn = parse_qs(u.query).get("partNumber", [""])[0]
        assert u.path == "/parts/search"
        code, body, ct = 200, None, "application/json"
        if pn == "OK": body = json.dumps({"part_number": "OK", "description": "Cap", "status": "active"})
        elif pn == "NOSTATUS": body = json.dumps({"part_number": "NOSTATUS", "description": "d"})
        elif pn == "LIST": body = json.dumps([1, 2])
        elif pn == "MISSING": code, body = 404, "{}"
        elif pn == "BOOM": code, body = 500, "{}"
        elif pn == "BADJSON": body, ct = "not json", "text/plain"
        data = body.encode(); self.send_response(code); self.send_header("Content-Type", ct)
        self.send_header("Content-Length", str(len(data))); self.end_headers(); self.wfile.write(data)
srv = HTTPServer(("127.0.0.1", 0), H); threading.Thread(target=srv.serve_forever, daemon=True).start()
from phase1_acquisition.apis.goodman_api import GoodmanAPI
GoodmanAPI.BASE_URL = f"http://127.0.0.1:{srv.server_port}"
api = GoodmanAPI(tempfile.mkdtemp())
out = {}
for pn in ["OK", "NOSTATUS", "LIST", "MISSING", "BOOM", "BADJSON"]:
    r = api.search_by_part_number(pn)
    if "error" in r: r["error"] = "<err>"
    r["fetched_at"] = "<scrubbed>"; out[pn] = r
GoodmanAPI.BASE_URL = "http://127.0.0.1:1"   # connection refused
r = api.search_by_part_number("DOWN"); r["error"] = "<err>"; r["fetched_at"] = "<scrubbed>"; out["DOWN"] = r
json.dump(out, open(sys.argv[1], "w"), indent=2)
