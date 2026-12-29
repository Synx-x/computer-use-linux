"""Replay a saved transcript turn by turn and print llama-server's per-step timings."""
import json,re,subprocess,sys,time,urllib.request
src=open('agent.py').read()
url=re.search(r'"--url",\s*default="([^"]+)"',src).group(1); model=re.search(r'"--model",\s*default="([^"]+)"',src).group(1)
p=subprocess.Popen(['bin/cul-new4','mcp'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True)
def rpc(i,m,a):
    p.stdin.write(json.dumps({'jsonrpc':'2.0','id':i,'method':m,'params':a})+'\n');p.stdin.flush()
    return json.loads(p.stdout.readline())
rpc(1,'initialize',{'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'t','version':'0'}})
act=next(t for t in rpc(2,'tools/list',{})['result']['tools'] if t['name']=='act')
spec=[{'type':'function','function':{'name':'act','description':act['description'],'parameters':act['inputSchema']}}]
msgs=json.load(open(sys.argv[1]))
if any('[image message]'==m.get('content') for m in msgs): print('note: saved images are placeholders, image steps under-measured')
for i,m in enumerate(msgs):
    if m['role']!='assistant': continue
    body={'model':model,'messages':msgs[:i],'tools':spec,'max_tokens':600,'reasoning_effort':'none','temperature':0.3}
    t=time.time(); r=json.load(urllib.request.urlopen(urllib.request.Request(url,json.dumps(body).encode(),{'Content-Type':'application/json'}),timeout=300))
    x=r.get('timings',{})
    print(f"step wall={time.time()-t:.2f}s cached={x.get('cache_n')} read={x.get('prompt_n')} read_ms={x.get('prompt_ms',0):.0f} wrote={x.get('predicted_n')} write_ms={x.get('predicted_ms',0):.0f}")
