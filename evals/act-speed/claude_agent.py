"""Run one eval task with Claude Code driving the page through computer-use-linux.

Usage: claude_agent.py --bin PATH --arm NAME --task TASK --events FILE --out FILE [--env K=V ...] [--model sonnet]
The page reports success to the events file, so the model's own claim never counts.
"""
import argparse, json, os, subprocess, tempfile, time, uuid

ap = argparse.ArgumentParser()
for k in ("--bin", "--arm", "--task", "--events", "--out"): ap.add_argument(k, required=True)
ap.add_argument("--env", action="append", default=[])
ap.add_argument("--model", default="sonnet")
ap.add_argument("--port", default="8765")
ap.add_argument("--no-hooks", action="store_true")
ap.add_argument("--max-seconds", type=int, default=420)
a = ap.parse_args()
env = {k: v for k, v in (kv.split("=", 1) for kv in a.env)}

# Load a fresh page through the same server binary.
srv = subprocess.Popen([a.bin, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env={**os.environ, **env})
n = 0
def rpc(m, p, note=False):
    global n
    d = {"jsonrpc": "2.0", "method": m, "params": p}
    if not note: n += 1; d["id"] = n
    srv.stdin.write(json.dumps(d) + "\n"); srv.stdin.flush()
    while not note:
        r = json.loads(srv.stdout.readline())
        if r.get("id") == n: return r
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "act-eval", "version": "1"}}); rpc("notifications/initialized", {}, True)
call = lambda t, x: rpc("tools/call", {"name": t, "arguments": x})["result"]
w = json.loads(call("list_windows", {})["content"][0]["text"]); w = w.get("windows", w) if isinstance(w, dict) else w
wid = next(x["window_id"] for x in w if "CUL Eval" in (x.get("title") or ""))
run = f"{a.arm}-{a.task}-{uuid.uuid4().hex[:6]}"
call("press_key", {"window_id": wid, "key": "ctrl+l"})
call("type_text", {"window_id": wid, "text": f"http://127.0.0.1:{a.port}/page.html?run={run}#{a.task}\n"})
srv.kill(); time.sleep(2.0)

cfg = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False)
json.dump({"mcpServers": {"cul": {"type": "stdio", "command": os.path.abspath(a.bin), "args": ["mcp"], "env": env}}}, cfg); cfg.close()
prompt = (f"Use only the mcp__cul__act tool. It drives a browser window whose window_id is {wid}. "
          "Do the task written in the page header. Look first with act steps=[], then act in batches. "
          "Stop as soon as the page says 'Task complete'.")
t = time.time()
try:
    p = subprocess.run(["claude", "-p", prompt, "--model", a.model, "--mcp-config", cfg.name, "--strict-mcp-config",
                        "--allowedTools", "mcp__cul__act", "--output-format", "json"] + (["--settings", '{"disableAllHooks":true}'] if a.no_hooks else []),
                       capture_output=True, text=True, timeout=a.max_seconds, cwd=os.path.dirname(os.path.abspath(__file__)))
    out = json.loads(p.stdout or "{}")
    if isinstance(out, list):
        out = next((x for x in reversed(out) if isinstance(x, dict) and x.get("type") == "result"), {})
except subprocess.TimeoutExpired:
    out = {"is_error": True, "result": "timeout"}
except ValueError:
    out = {"is_error": True, "result": (p.stdout or p.stderr)[-300:]}
wall = time.time() - t
evs = [json.loads(l) for l in open(a.events)] if os.path.exists(a.events) else []
mine = [e for e in evs if e.get("run") == run]
row = dict(arm=a.arm, task=a.task, run=run, model=a.model, wall_s=round(wall, 1), turns=out.get("num_turns"),
           api_s=round((out.get("duration_api_ms") or 0) / 1000, 1), cost_usd=out.get("total_cost_usd"),
           success=any(e.get("ev") == "done" for e in mine), wrong_clicks=max([e.get("wrong", 0) for e in mine] or [0]),
           error=out.get("is_error"), session=out.get("session_id"))
with open(a.out, "a") as f: f.write(json.dumps(row) + "\n")
print(json.dumps(row)); os.unlink(cfg.name)
