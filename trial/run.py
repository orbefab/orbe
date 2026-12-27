"""One trial run: build a card, run a sketch on it, check the card with mtools and fsck.fat.

usage: run.py <case> <orbe-run> [stop_ms]
cases: nano nano-edges nano-sdfat nano-screen s3

Needs sfdisk, mkfs.fat, fsck.fat and mtools on the PATH, and the sketch built into
`trial/build/<sketch>/`, as README.md says. It writes to `trial/out/<case>/`.
"""
import json,hashlib,subprocess,sys,os,time,shutil
R=os.path.dirname(os.path.abspath(__file__)); W=os.path.dirname(R)
case,runner=sys.argv[1],sys.argv[2]
stop_ms=int(sys.argv[3]) if len(sys.argv)>3 else None
D=f"{R}/out/{case}"; shutil.rmtree(D,ignore_errors=True); os.makedirs(D+"/blobs")
def sh(*a,**k): return subprocess.run(a,check=True,capture_output=True,text=True,timeout=60,**k).stdout
# An 8 GB card as a shop sells it: one FAT32 partition from sector 8192, 32 KB clusters.
BLOCKS=15523840; START=8192
img=D+"/start.img"
with open(img,"wb") as f: f.truncate(BLOCKS*512)
sh("sfdisk","-q",img,input=f"label: dos\nlabel-id: 0x0\nstart={START},type=c\n")
sh("mkfs.fat","-F32","-s","64","-i","01BE01BE","-n","CARD","--invariant","--offset",str(START),img,str((BLOCKS-START)//2))
open(D+"/hello.txt","w").write("a card says hello")
E=dict(os.environ,MTOOLS_SKIP_CHECK="1",SOURCE_DATE_EPOCH="1767225600")
P=f"{img}@@{START*512}"
sh("mcopy","-i",P,D+"/hello.txt","::hello.txt",env=E)
# Keep the bytes up to the last one that is not 0.
def front(path):
    out=0
    with open(path,"rb") as f:
        pos=0
        while pos<BLOCKS*512:
            try: pos=os.lseek(f.fileno(),pos,os.SEEK_DATA)
            except OSError: break
            end=os.lseek(f.fileno(),pos,os.SEEK_HOLE)
            f.seek(pos); data=f.read(end-pos).rstrip(b"\0")
            if data: out=pos+len(data)
            pos=end
        f.seek(0); return f.read((out+511)//512*512)
def blob(b):
    h=hashlib.sha256(b).hexdigest(); open(f"{D}/blobs/{h}","wb").write(b); return {"sha256":h,"bytes":len(b)}
image=front(img); print("image bytes",len(image), "nonzero blocks", sum(any(image[k:k+512]) for k in range(0,len(image),512)))
V=lambda v,u:{"value":v,"unit":u}
stage=lambda r:{"high_drop":V(0.0,"V"),"high_resistance":V(r,"ohm"),"low_drop":V(0.0,"V"),"low_resistance":V(r,"ohm")}
card=lambda cs,sck,di,do:{"name":"sd","kind":"sd_card","pins":{"VCC":"v33","GND":"gnd","CS":cs,"SCLK":sck,"DI":di,"DO":do},
  "output":stage(50.0),"input_threshold":{"low":V(0.25,"1"),"high":V(0.625,"1")},"image":blob(image),"blocks":BLOCKS}
src=lambda n,p,v:{"name":n,"kind":"voltage_source","pins":{"p":p,"n":"gnd"},"voltage":V(v,"V")}
res=lambda n,a,b,r:{"name":n,"kind":"resistor","pins":{"a":a,"b":b},"resistance":V(r,"ohm"),"ratings":{"power":None}}
if case.startswith("nano"):
    u=json.load(open(W+"/packages/engine/tests/netlist/fixtures/atmega328p.json"))
    fw={"nano-sdfat":"nano_sdfat","nano-screen":"nano_screen"}.get(case,"nano_log")
    u["firmware"]=open(f"{R}/build/{fw}/{fw}.ino.hex").read()
    parts=[src("v5","vcc",5.0),src("v3","v33",3.3),u,card("pb2","pb5","pb3","pb4"),res("rcs","v33","pb2",10e3)]
    if case=="nano-edges": parts.append({"name":"c1","kind":"capacitor","pins":{"a":"pb5","b":"gnd"},"capacitance":V(1e-13,"F"),"initial":None})
    if case=="nano-screen":
        parts.append({"name":"tft","kind":"st7789","pins":{"VCC":"v33","GND":"gnd","CS":"pb1","SCLK":"pb5","DIN":"pb3","DC":"pb0","RST":"pd7","BL":"v33"},"input_threshold":{"low":V(0.3,"1"),"high":V(0.7,"1")}})
    stop=stop_ms or 1500
else:
    rom=open(W+"/packages/scene/rom/esp32s3_rev0_rom.elf","rb").read()
    F=R+"/build/s3_log/s3_log.ino"
    flash=[dict(offset=o,**blob(open(F+x,"rb").read())) for o,x in ((0x8000,".partitions.bin"),(0x10000,".bin"))]
    u={"name":"u1","kind":"esp32s3","pins":{"VCC":"v33","GND":"gnd","GPIO10":"cs","GPIO11":"mosi","GPIO12":"sck","GPIO13":"miso"},
       "rom":blob(rom),"firmware":{"flash":flash},"output":stage(17.0),"pull_up_resistance":V(45e3,"ohm"),"leakage_resistance":V(66e6,"ohm"),
       "input_threshold":{"low":V(0.25,"1"),"high":V(0.75,"1")}}
    parts=[src("v3","v33",3.3),u,card("cs","sck","mosi","miso"),res("rcs","v33","cs",10e3)]
    stop=stop_ms or 1500
nets=sorted({n for p in parts for n in p["pins"].values()})
net={"version":1,"seed":0,"analysis":{"transient":{"stop_ps":stop*10**9,"max_step_ps":10**9,"grid_ps":10**9}},"ground":"gnd","nets":nets,"parts":parts}
json.dump(net,open(D+"/netlist.json","w"),indent=1)
t=time.time()
r=subprocess.run([runner,"run",D+"/netlist.json","--out",D+"/out"],capture_output=True,text=True,timeout=85)
wall=time.time()-t
print("exit",r.returncode,"wall %.2f s for %d ms, %.2fx real time"%(wall,stop,stop/1000/wall))
if r.returncode not in (0,1): print(r.stderr[-1500:]); sys.exit(1)
for d in json.load(open(D+"/out/diagnostics.json"))[:6]: print("diag",json.dumps(d)[:500])
T=D+"/out/traces/"
if not os.path.exists(T+"serial.csv"): print(r.stdout[-600:],r.stderr[-600:]); sys.exit(1)
rows=[l.split(",") for l in open(T+"serial.csv").read().splitlines()[1:]]
print("serial:\n"+"".join(chr(int(c[3])) for c in rows))
print("link rows",sum(1 for _ in open(T+"link.csv"))-1 if os.path.exists(T+"link.csv") else 0)
end=D+"/end.img"; shutil.copy(T+"card-sd.img",end); print("card out",os.path.getsize(end),"sha256",hashlib.sha256(open(end,"rb").read()).hexdigest()[:16])
os.truncate(end,BLOCKS*512); P=f"{end}@@{START*512}"
print(sh("mdir","-i",P,"::",env=E))
got=subprocess.run(["mtype","-i",P,"::LOG.CSV"],capture_output=True,env=E,timeout=60).stdout
want="".join(f"{i},{i*i%97}\r\n" for i in range(100))
s=0
for c in got: s=(s*31+c)&0xffffffff
print("mtools reads",len(got),"bytes, sum %X"%s,"RIGHT" if got==want.encode() else "WRONG")
part=D+"/part.img"
with open(end,"rb") as a,open(part,"wb") as b:
    a.seek(START*512); b.write(a.read(8<<20)); b.truncate((BLOCKS-START)*512)
f=subprocess.run(["fsck.fat","-n","-v",part],capture_output=True,text=True,timeout=60); print("fsck.fat exit",f.returncode, f.stdout.splitlines()[-1])
