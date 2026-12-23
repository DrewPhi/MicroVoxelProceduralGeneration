"""Private stdio bridge embedded by the native Studio binary. No project files."""
import json
import os
import queue
import subprocess
import sys
import threading

GUIDE = """You are Codex inside Frontier Studio. Help the developer edit the visible native world.
Use frontier for every inspection or change. It takes one command containing encoded JSON.
Use the supplied selection and camera. camera_m and ray origin_m are meters relative to the project datum. All edit positions are integer
project-local cells, 16 cells/m. The datum is the world center of cell [0,0,0].
Y is up. Query first. Keep structures grounded and changes small and coherent. Avoid touching the
camera or player. Existing moving bodies can be inspected but cannot be edited. Never claim an
unverified action, screenshot, file write or capability. Use plain text without Markdown. Be concise. Only modify what was requested.
Commands use an op field. Available examples:
{"op":"describe"}
{"op":"query","query":{"op":"scene"}}
{"op":"query","query":{"op":"materials"}}
{"op":"query","query":{"op":"cell","at":[0,0,0]}}
{"op":"query","query":{"op":"bounds","min":[0,0,0],"max":[4,4,4]}}
{"op":"query","query":{"op":"ray","origin_m":[0,2,0],"direction":[0,-1,0],"max_distance_m":16}}
{"op":"motion","start":0}
{"op":"transaction","if_version":0,"edits":[{"at":[0,0,0],"size":[1,1,1],"expect":"air","material":"wood"}]}
{"op":"blast","if_version":0,"at":[0,0,0],"radius":2,"impulse_ns":1}
{"op":"wind","if_version":0,"wind_m_s":[0,0,5]}
{"op":"drive","if_version":0,"shaft":"id","speed_rad_s":2,"torque_nm":20,"power_w":100}
{"op":"step","ticks":1}
{"op":"undo"} and {"op":"redo"} only on user request.
Use the latest returned version for changes. Bounds are half-open, max 4096 cells per query.
Transactions accept nonoverlapping dry boxes of the expected material, at most 1024 boxes/65536
cells total. Step advances the draft by 1 to 600 ticks at 60 Hz. Verify edits before finishing."""
TOOL = {"type":"function","name":"frontier","description":"Inspect or edit the active Studio draft with one JSON command.",
        "inputSchema":{"type":"object","properties":{"command":{"type":"string","description":"JSON-encoded engine command"}},"required":["command"],"additionalProperties":False}}
def emit(kind, **values):
    print(json.dumps(dict(type=kind, **values)), flush=True)

def read(stream, tag, inbox):
    try:
        for line in stream:
            inbox.put((tag,json.loads(line)))
    finally:
        inbox.put((tag,None))

def run():
    inbox = queue.Queue(128)
    process = subprocess.Popen(["codex","app-server","--listen","stdio://"],stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,text=True,encoding="utf-8",bufsize=1)
    def send(**obj):
        print(json.dumps(obj),file=process.stdin,flush=True)
    def request(method, ident, **params):
        send(id=ident,method=method,params=params)
    def answer(ident, data, structured):
        text=json.dumps(data)
        if len(text)>32000:
            data={"ok":False,"error":"Result too large. Narrow the query."}
            text=json.dumps(data)
        ok=bool(data.get('ok'))
        if structured:
            result={"success":ok,**({"structuredContent":data} if ok else {"errorMessage":text})}
        else:
            result={"success":ok,"contentItems":[{"type":"inputText","text":text}]}
        send(id=ident,result=result)
    try:
        for stream,tag in [(sys.stdin,"ui"),(process.stdout,"codex")]:
            threading.Thread(target=read,args=(stream,tag,inbox),daemon=True).start()
        request("initialize",1,clientInfo={"name":"frontier_studio","version":"0.6.7"},
                capabilities={"experimentalApi":True})
        tid=turn=pending=None
        calls={}
        while True:
            tag,msg=inbox.get()
            if msg is None:
                if tag=="ui":return
                raise RuntimeError("Codex stopped. Check codex login and update the CLI.")
            if tag=="ui":
                if msg["type"]=="prompt":pending=msg["text"]
                elif msg["type"]=="reply":
                    ident=msg["id"]
                    if ident in calls:answer(ident,msg["data"],calls.pop(ident))
                elif msg["type"]=="stop":
                    if tid and turn:request("turn/interrupt",4,threadId=tid,turnId=turn)
                    else:return
            elif 'method' in msg:
                method=msg['method']
                p=msg.get('params',{})
                if method=="item/tool/call":
                    ident=msg["id"]
                    structured=p.get("supportedResultFormat")=="structuredContent"
                    try:
                        if p["tool"]!="frontier" or not isinstance(p["arguments"],dict):raise ValueError("Unknown tool")
                        cmd=json.loads(p["arguments"]["command"])
                        if not isinstance(cmd,dict):raise ValueError("Expected command object")
                        calls[ident]=structured
                        emit("command",id=ident,data=cmd)
                    except (KeyError,TypeError,ValueError) as e:
                        answer(ident,{"ok":False,"error":str(e)},structured)
                elif "id" in msg:
                    send(id=msg["id"],error={"code":-32601,"message":"Studio only accepts scene tools"})
                elif method=="item/agentMessage/delta":emit("delta",text=p["delta"])
                elif method=="turn/started":turn=p["turn"]["id"]
                elif method=="turn/completed":
                    turn=None
                    err=p["turn"].get("error") or {}
                    emit("done",text=err.get("message",""))
                elif method=="error" and not p.get("willRetry"):
                    emit("error",text=p.get("error",{}).get("message","Codex error"))
            elif "error" in msg:
                raise RuntimeError(msg["error"].get('message','Codex protocol error'))
            elif msg.get("id")==1:
                send(method="initialized")
                request("thread/start",2,ephemeral=True,environments=[],isolatedDynamicTools=True,dynamicTools=[TOOL],
                        baseInstructions="Assist with voxel editing through the provided scene tool only.",developerInstructions=GUIDE,approvalPolicy="never",sandbox="read-only")
            elif msg.get("id")==2:
                tid=msg["result"]["thread"]["id"]
                emit("ready")
            if tid and pending is not None:
                request("turn/start",3,threadId=tid,input=[{"type":"text","text":pending}])
                pending=None
    finally:
        process.terminate()
        try:process.wait(3)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
if __name__=="__main__":
    try:run()
    except Exception as exc:emit("offline",text=str(exc))
