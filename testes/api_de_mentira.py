# Servidor de mentira: responde como a API, primeiro pedindo um comando, depois um texto com o resultado
import json,sys,threading
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
LOG=open(sys.argv[2],'w',encoding='utf-8',buffering=1)
CMD=open(sys.argv[3],encoding='utf-8').read().split('\n')
class H(BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(s,*a): pass
    def corpo(s,b,tipo='application/json',cod=200):
        s.send_response(cod); s.send_header('content-type',tipo); s.send_header('content-length',str(len(b))); s.end_headers(); s.wfile.write(b)
    def do_GET(s): LOG.write('GET '+s.path+'\n'); s.corpo(b'{}')
    do_HEAD=do_GET
    def do_POST(s):
        d=s.rfile.read(int(s.headers.get('content-length',0) or 0)); LOG.write('POST '+s.path+' '+str(len(d))+'\n')
        try: q=json.loads(d)
        except Exception: q={}
        if 'count_tokens' in s.path: return s.corpo(b'{"input_tokens":10}')
        if '/messages' not in s.path: return s.corpo(b'{}')
        m=q.get('messages',[]); res=[]
        for x in m:
            if isinstance(x['content'],list): res+=[c for c in x['content'] if c.get('type')=='tool_result']
        if res: LOG.write('RESULTADO '+json.dumps(res[-1],ensure_ascii=False)[:3000]+'\n')
        tem=any(t.get('name')=='Bash' for t in q.get('tools',[])); LOG.write(f"modelo {q.get('model')} stream {q.get('stream')} ferramentas {[t.get('name') for t in q.get('tools',[])]}\n")
        if tem and len(res)<len([c for c in CMD if c]):
            c=CMD[len(res)]; bloco=json.loads(c) if c[0]=='{' else {'name':'Bash','input':{'command':c,'description':'teste'}}
            cont=[{'type':'tool_use','id':f'toolu_{len(res):04}',**bloco}]; fim='tool_use'
        else: cont=[{'type':'text','text':'Resposta de mentira: tudo certo no Pyxel, acentuação também.'}]; fim='end_turn'
        base={'id':'msg_1','type':'message','role':'assistant','model':q.get('model','x'),'content':[],'stop_reason':None,'stop_sequence':None,'usage':{'input_tokens':10,'output_tokens':1}}
        if not q.get('stream'): return s.corpo(json.dumps({**base,'content':cont,'stop_reason':fim}).encode())
        ev=[('message_start',{'message':base})]
        for i,c in enumerate(cont):
            if c['type']=='text': ev+=[('content_block_start',{'index':i,'content_block':{'type':'text','text':''}})]+[('content_block_delta',{'index':i,'delta':{'type':'text_delta','text':p+' '}}) for p in c['text'].split()]
            else: ev+=[('content_block_start',{'index':i,'content_block':{**c,'input':{}}}),('content_block_delta',{'index':i,'delta':{'type':'input_json_delta','partial_json':json.dumps(c['input'])}})]
            ev+=[('content_block_stop',{'index':i})]
        ev+=[('message_delta',{'delta':{'stop_reason':fim,'stop_sequence':None},'usage':{'output_tokens':9}}),('message_stop',{})]
        s.corpo(''.join(f'event: {n}\ndata: {json.dumps({"type":n,**v})}\n\n' for n,v in ev).encode(),'text/event-stream')
ThreadingHTTPServer(('127.0.0.1',int(sys.argv[1])),H).serve_forever()
