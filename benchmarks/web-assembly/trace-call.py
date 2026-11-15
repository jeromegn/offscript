#!/usr/bin/env python3
"""Single-step hot iterations in one child spawned here (Linux x86-64 only).

No process lookup, unit control, group signals, or termination is used. Record
Popen's exact PID before ptrace; restore every temporary breakpoint and detach
in finally, then let that child finish. Architectural instruction traces are
separate evidence from hardware retired-instruction counters and wall timing.
"""
import argparse,ctypes,hashlib,json,os,re,resource,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser(description=__doc__);p.add_argument('--binary',required=True);p.add_argument('--source',required=True);p.add_argument('--out',required=True);p.add_argument('--mode',choices=['native','2','inf'],default='2');p.add_argument('--cpu',default='3');p.add_argument('--entry-size',type=int,help='Disambiguate repeated unnamed-module symbols');p.add_argument('--entry',default='fs_scalar_body_work-',help='Substring of the JIT function containing the loop');p.add_argument('--contains',help='Keep only loop iterations reaching this symbol substring');p.add_argument('--exact',action='store_true',help='Match the complete entry symbol');p.add_argument('--call',action='store_true',help='Trace one function activation, not a loop iteration');a=p.parse_args()
root=Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True);binary=str(Path(a.binary).resolve());script=root/'driver.js'
source=Path(a.source).read_text();source,changed=source.replace('var answer=work(',"console.log('TRACE_READY');Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,5000);var answer=work(",1),source.count('var answer=work(')
if changed!=1:raise ValueError('Expected an original call-matrix source')
script.write_text(source)
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache'),FERROSCRIPT_PERF_MAP='1')
for key in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY','FERROSCRIPT_WASM_TRACE']:env.pop(key,None)
if a.mode!='native':env['FERROSCRIPT_TIER_THRESHOLD']=a.mode
cmd=['taskset','-c',a.cpu,binary,'run',str(script)]+(['--tiered']if a.mode!='native'else[])
def stack_limit():
 soft,hard=resource.getrlimit(resource.RLIMIT_STACK)
 resource.setrlimit(resource.RLIMIT_STACK,(16*1024*1024,hard))
with(root/'warm.log').open('w')as log:subprocess.run(cmd,env=env,stdout=log,stderr=subprocess.STDOUT,check=True,preexec_fn=stack_limit)
if 'FERRO_TRACE_MAIN_PID ' not in (root/'warm.log').read_text():raise ValueError('Use the web_assembly_trace_cli example, not the worker-thread production CLI')
libc=ctypes.CDLL(None,use_errno=True);libc.ptrace.restype=ctypes.c_long
class Registers(ctypes.Structure):
 _fields_=[(n,ctypes.c_ulonglong)for n in 'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs'.split()]
child=subprocess.Popen(cmd,env=env,stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True,preexec_fn=stack_limit)
# This exact child is the only process ptrace will ever control.
pid=child.pid;started=time.time();(root/'spawn.json').write_text(json.dumps(dict(pid=pid,command=cmd,binary_sha256=hashlib.file_digest(open(binary,"rb"),"sha256").hexdigest(),started=started,mode=a.mode,cpu=a.cpu,load=os.getloadavg()),indent=2)+'\n')
marker=child.stderr.readline()
if marker.strip()!=f'FERRO_TRACE_MAIN_PID {pid}':raise RuntimeError('main-thread trace host marker missing')
ready=child.stdout.readline()
if ready.strip()!='TRACE_READY':raise RuntimeError(('own-child readiness marker missing',ready))
def ptrace(request,address=0,data=0):
 ctypes.set_errno(0);result=libc.ptrace(request,ctypes.c_int(pid),ctypes.c_void_p(address),ctypes.c_void_p(data))
 error=ctypes.get_errno()
 if result==-1 and error:raise OSError(error,os.strerror(error))
 return result & ((1<<64)-1)
def stopped():
 _,status=os.waitpid(pid,0)
 if not os.WIFSTOPPED(status):raise RuntimeError(('child exited while tracing',status))
 if os.WSTOPSIG(status)!=5 and os.WSTOPSIG(status)!=19:raise RuntimeError(('unexpected child stop',status))
def regs():
 r=Registers();ptrace(12,0,ctypes.addressof(r));return r
attached=False;original={};rows=[]
try:
 mapping=Path(f'/tmp/perf-{pid}.map')
 deadline=time.monotonic()+20
 while True:
  if child.poll()is not None:raise RuntimeError('Child finished before its hot code was ready')
  if mapping.exists()and mapping.stat().st_mtime>=started-1:
   lines=mapping.read_text().splitlines()
   if any(a.entry in line for line in lines):break
  if time.monotonic()>deadline:raise TimeoutError('own child JIT map')
  time.sleep(.02)
 time.sleep(.25)
 ptrace(16);attached=True;stopped()
 symbols=[]
 for line in mapping.read_text().splitlines():
  parts=line.split(' ',2)
  if len(parts)==3:symbols.append((int(parts[0],16),int(parts[1],16),parts[2]))
 (root/'symbols.json').write_text(json.dumps(symbols,indent=2)+'\n')
 candidates=[s for s in symbols if (s[2]==a.entry if a.exact else a.entry in s[2]) and (a.entry_size is None or s[1]==a.entry_size)]
 begin,size,name=max(candidates,key=lambda s:s[1])
 with open(f'/proc/{pid}/mem','rb',buffering=0)as memory:memory.seek(begin);data=memory.read(size)
 body=root/'caller.bin';body.write_bytes(data)
 assembly=subprocess.check_output(['objdump','-D','-b','binary','-m','i386:x86-64',str(body)],text=True);(root/'caller.asm').write_text(assembly)
 jumps=[]
 for line in assembly.splitlines():
  m=re.match(r'\s*([0-9a-f]+):.*\tj[a-z]+\s+(?:0x)?([0-9a-f]+)',line)
  if m:
   at,target=(int(v,16)for v in m.groups())
   if target<at:jumps.append((at-target,target))
 loop=begin if a.call else begin+max(jumps)[1];word=ptrace(2,loop);original[loop]=word
 def breakpoint():ptrace(5,loop,(word&~255)|204)
 def restore():ptrace(5,loop,word)
 for warm in range(5):
  breakpoint();ptrace(7);stopped();r=regs()
  if r.rip!=loop+1:raise RuntimeError(('unexpected breakpoint',hex(r.rip),hex(loop)))
  restore();r.rip=loop;ptrace(13,0,ctypes.addressof(r))
  if warm<4:ptrace(9);stopped()
 iteration=0;attempt=0
 while iteration<3:
  if attempt>=512:raise RuntimeError('selected operation not reached in own child')
  selected=[]
  if a.call:
   if attempt:
    breakpoint();ptrace(7);stopped();r=regs();restore();r.rip=loop;ptrace(13,0,ctypes.addressof(r))
   with open(f'/proc/{pid}/mem','rb',buffering=0)as memory:memory.seek(regs().rsp);return_pc=int.from_bytes(memory.read(8),'little')
  for step in range(10000):
   r=regs();owner=next((s for s in symbols if s[0]<=r.rip<s[0]+s[1]),None)
   selected.append(dict(iteration=iteration,pc=r.rip,symbol=owner[2]if owner else None,offset=r.rip-owner[0]if owner else None))
   ptrace(9);stopped()
   if regs().rip==(return_pc if a.call else loop):break
  else:raise RuntimeError('instruction limit in one own-child iteration')
  attempt+=1
  if a.contains is None or any(a.contains in (r['symbol']or'')for r in selected):rows.extend(selected);iteration+=1
 # Dump only reached JIT functions from this locally generated program.
 with open(f'/proc/{pid}/mem','rb',buffering=0)as memory:
  for index,(address,length,symbol)in enumerate(symbols):
   if not any(r['symbol']==symbol for r in rows):continue
   memory.seek(address);file=root/f'function-{index}.bin';file.write_bytes(memory.read(length))
   (root/f'function-{index}.asm').write_text(subprocess.check_output(['objdump','-D','-b','binary','-m','i386:x86-64',str(file)],text=True))
finally:
 if attached:
  for address,word in original.items():
   try:ptrace(5,address,word)
   except OSError:pass
  try:ptrace(17)
  except OSError:pass
stdout,stderr=child.communicate(timeout=60);(root/'child.log').write_text(marker+ready+stdout+stderr)
if child.returncode:raise RuntimeError(('own child',child.returncode))
(root/'trace.json').write_text(json.dumps(rows,indent=2)+'\n')
summary={}
for row in rows:summary.setdefault(str(row['iteration']),{}).setdefault(row['symbol']or'non-JIT',0);summary[str(row['iteration'])][row['symbol']or'non-JIT']+=1
(root/'summary.json').write_text(json.dumps(summary,indent=2)+'\n');print(json.dumps(summary,indent=2))
