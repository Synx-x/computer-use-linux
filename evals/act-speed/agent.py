"""Run one eval task: a model drives the eval page through computer-use-linux's act tool.

Usage: agent.py --bin PATH --arm NAME --task TASK --events FILE --out FILE [--env K=V ...]
The page reports success to the events file, so the model's own claim never counts.
"""
import argparse, base64, json, os, subprocess, time, urllib.request, uuid

ap = argparse.ArgumentParser()
ap.add_argument("--bin", required=True)
ap.add_argument("--arm", required=True)
ap.add_argument("--task", required=True)
ap.add_argument("--events", required=True)
ap.add_argument("--out", required=True)
ap.add_argument("--env", action="append", default=[])
ap.add_argument("--url", default="http://127.0.0.1:8080/v1/chat/completions")
ap.add_argument("--model", default="qwen4-35b-a3b")
ap.add_argument("--port", default="8765")
ap.add_argument("--max-turns", type=int, default=30)
ap.add_argument("--max-seconds", type=int, default=420)
a = ap.parse_args()

env = dict(os.environ)
for kv in a.env:
    k, v = kv.split("=", 1); env[k] = v
srv = subprocess.Popen([a.bin, "mcp"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, env=env)
rid = 0
def rpc(method, params, note=False):
    global rid
    msg = {"jsonrpc": "2.0", "method": method, "params": params}
    if not note: rid += 1; msg["id"] = rid
    srv.stdin.write(json.dumps(msg) + "\n"); srv.stdin.flush()
    if note: return None
    while True:
        r = json.loads(srv.stdout.readline())
        if r.get("id") == rid: return r
rpc("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "act-eval", "version": "1"}})
rpc("notifications/initialized", {}, True)
tools = {t["name"]: t for t in rpc("tools/list", {})["result"]["tools"]}
call = lambda n, args: rpc("tools/call", {"name": n, "arguments": args})["result"]

wins = json.loads(call("list_windows", {})["content"][0]["text"])
wins = wins.get("windows", wins) if isinstance(wins, dict) else wins
win = next(w for w in wins if "CUL Eval" in (w.get("title") or ""))
wid = win["window_id"]
run = f"{a.arm}-{a.task}-{uuid.uuid4().hex[:6]}"
# Load a fresh page: a new query string forces a full reload.
call("press_key", {"window_id": wid, "key": "ctrl+l"})
call("type_text", {"window_id": wid, "text": f"http://127.0.0.1:{a.port}/page.html?run={run}#{a.task}\n"})
time.sleep(2.0)

act = tools["act"]
spec = [{"type": "function", "function": {"name": "act", "description": act["description"], "parameters": act["inputSchema"]}}]
system = ("You operate a web browser through the act tool. Its window_id is %d. The task is written in the page header. "
          "Look first with act steps=[]. Then act in batches. Coordinates are window-relative. "
          "When the page says 'Task complete', reply with the word DONE and no tool call." % wid)
msgs = [{"role": "system", "content": system}, {"role": "user", "content": "Do the task shown in the browser window."}]

def page_done():
    try:
        for line in open(a.events):
            e = json.loads(line)
            if e.get("run") == run and e.get("ev") == "done": return e
    except FileNotFoundError: pass
    return None

stats = dict(arm=a.arm, task=a.task, run=run, turns=0, model_s=0.0, tool_s=0.0, images=0, prompt_tokens=0, completion_tokens=0, errors=0, marks_clicks=0)
start = time.time(); done = None
while stats["turns"] < a.max_turns and time.time() - start < a.max_seconds:
    body = {"model": a.model, "messages": msgs, "tools": spec, "max_tokens": 600, "reasoning_effort": "none", "temperature": 0.3}
    t = time.time()
    try:
        r = json.load(urllib.request.urlopen(urllib.request.Request(a.url, json.dumps(body).encode(), {"Content-Type": "application/json"}), timeout=300))
    except Exception as e:
        stats["errors"] += 1; stats["last_error"] = str(e)[:300]; break
    stats["model_s"] += time.time() - t; stats["turns"] += 1
    u = r.get("usage", {}); stats["prompt_tokens"] += u.get("prompt_tokens", 0); stats["completion_tokens"] += u.get("completion_tokens", 0)
    m = r["choices"][0]["message"]; tc = m.get("tool_calls") or []
    msgs.append({"role": "assistant", "content": m.get("content") or "", "tool_calls": tc} if tc else {"role": "assistant", "content": m.get("content") or ""})
    if not tc:
        done = page_done()
        if done: break
        msgs.append({"role": "user", "content": "The page does not show 'Task complete' yet. Continue with the act tool."}); continue
    images = []
    for c in tc:
        try: args = json.loads(c["function"]["arguments"] or "{}")
        except ValueError: args = {}
        args["window_id"] = wid
        stats["marks_clicks"] += sum(1 for s in args.get("steps") or [] if isinstance(s, dict) and isinstance(s.get("click"), dict) and s["click"].get("mark") is not None)
        t = time.time(); res = call("act", args); stats["tool_s"] += time.time() - t
        text = "\n".join(x.get("text", "") for x in res.get("content", []) if x.get("type") == "text")
        for x in res.get("content", []):
            if x.get("type") == "image": images.append(x)
        msgs.append({"role": "tool", "tool_call_id": c["id"], "content": text})
    if images:
        stats["images"] += len(images)
        msgs.append({"role": "user", "content": [{"type": "text", "text": "Image returned by the last act call:"}] +
                     [{"type": "image_url", "image_url": {"url": f"data:{x['mimeType']};base64,{x['data']}"}} for x in images]})
    done = page_done()
    if done: break
stats["wall_s"] = round(time.time() - start, 1)
stats["success"] = bool(done)
evs = [json.loads(l) for l in open(a.events)] if os.path.exists(a.events) else []
stats["wrong_clicks"] = max([e.get("wrong", 0) for e in evs if e.get("run") == run] or [0])
stats["model_s"] = round(stats["model_s"], 1); stats["tool_s"] = round(stats["tool_s"], 1)
with open(a.out, "a") as f: f.write(json.dumps(stats) + "\n")
with open(a.out + f".{run}.transcript.json", "w") as f:
    json.dump([{k: (v if k != "content" or not isinstance(v, list) else "[image message]") for k, v in x.items()} for x in msgs], f, indent=1)
print(json.dumps(stats))
srv.kill()
