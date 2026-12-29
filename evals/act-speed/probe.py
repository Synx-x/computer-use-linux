import json,subprocess,sys,time,os
env=dict(os.environ,COMPUTER_USE_LINUX_ACT_OBSERVE=sys.argv[2]) if sys.argv[2]!='-' else dict(os.environ)
p=subprocess.Popen([sys.argv[1],'mcp'],stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,text=True,env=env);i=0
def rpc(m,a):
    global i;i+=1;p.stdin.write(json.dumps({'jsonrpc':'2.0','id':i,'method':m,'params':a})+'\n');p.stdin.flush()
    while True:
        r=json.loads(p.stdout.readline())
        if r.get('id')==i:return r
rpc('initialize',{'protocolVersion':'2025-06-18','capabilities':{},'clientInfo':{'name':'p','version':'0'}})
p.stdin.write(json.dumps({'jsonrpc':'2.0','method':'notifications/initialized','params':{}})+'\n');p.stdin.flush()
w=json.loads(rpc('tools/call',{'name':'list_windows','arguments':{}})['result']['content'][0]['text']);w=w.get('windows',w)
wid=next(x['window_id'] for x in w if 'CUL Eval' in (x.get('title') or ''))
for args in json.loads(sys.argv[3]):
    args['window_id']=wid;t=time.time();r=rpc('tools/call',{'name':'act','arguments':args})['result'];dt=time.time()-t
    for c in r['content']:
        print(f'{dt:.2f}s', c['type'], c.get('text','')[:1500] if c['type']=='text' else len(c.get('data','')))
