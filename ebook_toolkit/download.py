import subprocess, os, sys, time, json, zipfile, re, urllib.request, urllib.parse
base=sys.argv[2]; UA={"User-Agent":"ebook-toolkit/0.1"}
items=[l.rstrip("\n").split("|") for l in open(sys.argv[1]) if l.strip() and not l.startswith("#")]
status=json.load(open(base+"/status.json")) if os.path.exists(base+"/status.json") else {}
def textsize(p):
    z=zipfile.ZipFile(p); n=0
    for i in z.infolist():
        if re.search(r"\.x?html?$",i.filename): n+=len(re.sub(rb"<[^>]+>",b"",z.read(i)))
    return n
for i,(src,title,author,lang) in enumerate(items):
    key=f"{i:03d}"
    if status.get(key,{}).get("ok"): continue
    d=f"{base}/{key}"; os.makedirs(d,exist_ok=True); p=f"{d}/book.epub"
    if src.startswith("G:"):
        u=f"https://www.gutenberg.org/ebooks/{src[2:]}.epub3.images"
    else:
        u="https://ws-export.wmcloud.org/?"+urllib.parse.urlencode({"format":"epub-3","lang":"fr","page":src[2:],"fonts":""})
    err=None
    for a in range(3):
        try:
            r=subprocess.run(["curl","-sSL","-f","-m","900","-A",UA["User-Agent"],"-o",p,u],capture_output=True,text=True)
            if r.returncode: raise Exception(r.stderr.strip())
            zipfile.ZipFile(p).testzip(); err=None; break
        except Exception as e:
            err=str(e)[:200]; time.sleep(60*(a+1))
    ts=None
    if not err:
        try: ts=textsize(p)
        except Exception as e: err="bad zip "+str(e)[:100]
    ok = err is None and ts and ts>15000
    status[key]={"src":src,"title":title,"author":author,"lang":lang,"ok":bool(ok),"err":err,"text":ts,"path":p}
    print(key,"OK " if ok else "BAD",ts,title,err or "",flush=True)
    json.dump(status,open(base+"/status.json","w"),ensure_ascii=False,indent=1)
    time.sleep(15 if src.startswith("W:") else 2)
