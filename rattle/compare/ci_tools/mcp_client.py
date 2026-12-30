"""Минимальный клиент MCP по HTTP (только localhost)."""
import json, urllib.request
class Mcp:
    def __init__(self, port):
        self.url=f'http://127.0.0.1:{port}/mcp'; self.sid=None; self.n=0
        self.op=urllib.request.build_opener(urllib.request.ProxyHandler({}))
        self.rpc('initialize',{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"cmp","version":"1"}})
        self.rpc('notifications/initialized',{},note=True)
    def rpc(self, method, params, note=False):
        self.n+=1
        m={"jsonrpc":"2.0","method":method,"params":params}
        if not note: m["id"]=self.n
        h={"Content-Type":"application/json","Accept":"application/json, text/event-stream"}
        if self.sid: h["Mcp-Session-Id"]=self.sid; h["Mcp-Protocol-Version"]="2025-06-18"
        r=self.op.open(urllib.request.Request(self.url,data=json.dumps(m,ensure_ascii=False).encode(),headers=h,method='POST'),timeout=300)
        self.sid=r.headers.get('Mcp-Session-Id') or self.sid
        raw=r.read().decode()
        if raw.lstrip().startswith(('event:','data:','id:')):
            for line in raw.splitlines():
                if line.startswith('data:'):
                    b=line[5:].strip()
                    if b:
                        d=json.loads(b)
                        if 'result' in d or 'error' in d: return d
            return {}
        return json.loads(raw) if raw.strip() else {}
    def call(self, name, args):
        return self.rpc('tools/call',{"name":name,"arguments":args})
