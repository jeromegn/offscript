#!/usr/bin/env python3
"""Generate dynamic integer/memory Wasm shapes and measure native code size.

This is original encoding code, not external assembler output. No downloads.
--binary must be built with scripts/agent-cargo.sh. Compilation time is recorded
inside JS after initializing WebAssembly; process time is not compile time.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import time

p=argparse.ArgumentParser(description=__doc__)
p.add_argument('--binary',required=True)
p.add_argument('--out',required=True)
p.add_argument('--cpu',default='3')
p.add_argument('--compiler',choices=['quick','full'],default='quick')
p.add_argument('--runs',type=int,default=3)
p.add_argument('--max-load',type=float)
p.add_argument('--export-all',action='store_true',help='Keep every function reachable; control for dead-function elimination')
p.add_argument('--reachable-all',action='store_true',help='One export calls every private function, separating reachability from host entries')
p.add_argument('--node-eager',action='store_true',help='Use the supplied Node binary with eager TurboFan compilation')
a=p.parse_args()
root=Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
binary=str(Path(a.binary).resolve())
def u(n):
    result=[]
    while True:
        b=n&127;n>>=7;result.append(b|(128 if n else 0))
        if not n:return bytes(result)
def signed(n):
    result=[]
    while True:
        b=n&127;n>>=7;done=(n==0 and not b&64) or (n==-1 and b&64)
        result.append(b|(0 if done else 128))
        if done:return bytes(result)
def section(i,b):return bytes([i])+u(len(b))+b
def module(shape):
    if shape=='integer-many':
        count=4096;locals=bytes([0])
        # x = x * 1664525 + 1013904223. x is the dynamic parameter.
        operation=bytes([32,0,65])+signed(1664525)+bytes([108,65])+signed(1013904223)+bytes([106,33,0])
    else:
        count=16;locals=bytes([1,1,127])
        # a = x & 0x1ffffc; mem[a] ^= x; x += 4, all dynamic/observable.
        operation=bytes([32,0,65])+signed(2097148)+bytes([113,34,1,32,1,40,2,0,32,0,115,54,2,0,32,0,65,4,106,33,0])
    repeats=max(1,(1048576//count-8)//len(operation))
    body=locals+operation*repeats+bytes([32,0,11])
    if a.export_all and a.reachable_all: raise ValueError('Choose one reachability control')
    total=count+(1 if a.reachable_all else 0)
    code=u(total)+(u(len(body))+body)*count
    if a.reachable_all:
        aggregator=bytes([0])+b''.join(bytes([32,0,16])+u(i)+bytes([33,0]) for i in range(count))+bytes([32,0,11])
        code+=u(len(aggregator))+aggregator
    exports=u(count if a.export_all else 1)+u(3)+b'run'+bytes([0])+u(count if a.reachable_all else 0)
    if a.export_all:
        for index in range(1,count):
            name=('f'+str(index)).encode();exports+=u(len(name))+name+bytes([0])+u(index)
    return b'\0asm\1\0\0\0'+section(1,bytes([1,96,1,127,1,127]))+section(3,u(total)+bytes(total))+section(5,bytes([1,1,32,32]))+section(7,exports)+section(10,code),count,repeats

record={'binary':binary,'sha256':hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),
        'compiler':'node-eager'if a.node_eager else a.compiler,'cpu':a.cpu,'export_all':a.export_all,'reachable_all':a.reachable_all,'rows':[]}
for shape in ['integer-many','memory-few']:
    wasm,count,repeats=module(shape)
    (root/(shape+'.wasm')).write_bytes(wasm)
    # Hex source is compact relative to a decimal array; the engine's decoder
    # runs before the timed compile region and preserves byte reproducibility.
    script=root/(shape+'.js')
    script.write_text("const hex='"+wasm.hex()+"';const bytes=new Uint8Array(hex.length/2);for(let i=0;i<bytes.length;i++)bytes[i]=parseInt(hex.slice(i*2,i*2+2),16);new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0]));const start=performance.now();const compiled=new WebAssembly.Module(bytes);console.log('COMPILE',bytes.length,performance.now()-start);const run=new WebAssembly.Instance(compiled).exports.run;console.log('RESULT',run(17));\n")
    env=dict(os.environ,FERROSCRIPT_WASM_TRACE='1',FERROSCRIPT_WASM_COMPILER=a.compiler,
             FERROSCRIPT_CACHE_DIR=str(root/'cache'))
    for name in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY']:
        env.pop(name,None)
    for repeat in range(-1,a.runs):
        while a.max_load is not None and os.getloadavg()[0]>a.max_load:time.sleep(5)
        result=subprocess.run(['systemd-run','--user','--scope','-q','-p','MemoryMax=24G',
            '-p','MemorySwapMax=0','--','timeout','300','taskset','-c',a.cpu,binary,*(['--no-liftoff','--no-wasm-lazy-compilation']if a.node_eager else['run']),str(script)],
            env=env,capture_output=True,text=True,timeout=330)
        (root/f'{shape}-{repeat}.log').write_text(result.stdout+result.stderr)
        if result.returncode:raise RuntimeError(result.stderr)
        if repeat<0:continue
        text=None if a.node_eager else int(re.findall(r'WebAssembly compiled:.*text_bytes=(\d+)',result.stderr)[-1])
        image=None if a.node_eager else int(re.findall(r'WebAssembly layout:.*native_image=(\d+)',result.stderr)[-1])
        elapsed=float(re.search(r'COMPILE\s+\d+\s+(\S+)',result.stdout)[1])
        row=dict(shape=shape,functions=count,repeats=repeats,wasm_bytes=len(wasm),
                 text_bytes=text,native_image_bytes=image,text_per_mib=None if text is None else text*1048576/len(wasm),
                 native_image_per_mib=None if image is None else image*1048576/len(wasm),compile_ms=elapsed,load=list(os.getloadavg()))
        record['rows'].append(row);print(json.dumps(row),flush=True)
        (root/'results.json').write_text(json.dumps(record,indent=2)+'\n')
