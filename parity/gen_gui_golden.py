"""Golden for GUI text rendering from the original Python gui.py (73e40cd), without a display.
Usage (in a 73e40cd checkout): python parity/gen_gui_golden.py <golden_dir>"""
import json, os, sys, types
from pathlib import Path
sys.path.insert(0, os.getcwd())
gd = Path(sys.argv[1])
import gui
class Text:
    def __init__(self): self.buf = []
    def insert(self, _where, s): self.buf.append(s)
    def config(self, **k): pass
    def delete(self, *a): self.buf = []
    def bind(self, *a): pass
    def index(self, *a): return "1.0"
class Var:
    def __init__(self): self.v = None
    def set(self, v): self.v = v
    def get(self): return self.v
def mk(show_raw=False):
    g = gui.HVACSearchGUI.__new__(gui.HVACSearchGUI)
    g.results_text = Text(); g.status_var = Var(); g.show_raw = types.SimpleNamespace(get=lambda: show_raw)
    g.current_results = None; g._last_fts_hits = []; g.search_entry = types.SimpleNamespace(delete=lambda *a: None)
    return g
p1 = json.loads((gd / "phase1.json").read_text(encoding="utf-8"))
en = json.loads((gd / "enrich_keyword.json").read_text(encoding="utf-8"))
idx = json.loads((gd / "index.json").read_text(encoding="utf-8"))
out = {}
def run(name, results, enriched, raw=False, sv="0131M00008P"):
    g = mk(raw); g.display_results(sv, results, enriched)
    out[name] = {"text": "".join(g.results_text.buf), "status": g.status_var.v, "has_current": g.current_results is not None}
run("formatted_enriched", p1["search_hit"], en["0131M00008P"])
run("formatted_plain", p1["search_miss"], None, sv="NOPE-1")
run("model", p1["model"], None, sv="ARUF37C14")
hits = idx["searches"]["0131M00008P"]
run("fts", {"status": "ok", "source": "fts", "hits": hits, "count": len(hits)}, None)
run("fts_empty", {"status": "ok", "source": "fts", "hits": [], "count": 0}, None, sv="zzz")
g = mk(); g.results_text.buf = []; g._maybe_show_mock_banner({"a": {"source": "mock"}}); out["mock_banner_top"] = "".join(g.results_text.buf)
g = mk(); g._maybe_show_mock_banner(p1["search_hit"]); out["mock_banner_phase1"] = "".join(g.results_text.buf)
g = mk(); g._maybe_show_mock_banner({"x": [{"live_fallback": True}]}); out["mock_banner_list"] = "".join(g.results_text.buf)
g = mk(); 
try:
    gui.messagebox.showerror = lambda *a, **k: None
    g.display_error("boom"); out["error"] = {"text": "".join(g.results_text.buf), "status": g.status_var.v}
except Exception as e: out["error"] = str(e)
(gd / "gui.json").write_text(json.dumps(out, indent=2, ensure_ascii=False), encoding="utf-8")
print("ok")
