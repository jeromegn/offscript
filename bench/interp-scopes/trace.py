#!/usr/bin/env python3
"""Audit one native loop iteration by parent ptrace; never used for timings.
Offset is from the loop function's symbol, taken from its cached ELF disassembly.
"""
import argparse,bisect,collections,ctypes,json,os,re,signal,subprocess,time
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--pc-stack',type=lambda x:int(x,0));p.add_argument('--memory-stack',type=lambda x:int(x,0));p.add_argument('--until-return',action='store_true');p.add_argument('--skip',type=int,default=0);p.add_argument('--mode',choices=['native','interp'],default='interp');p.add_argument('--binary',required=True);p.add_argument('--cache',required=True);p.add_argument('--file',required=True);p.add_argument('--symbol',default='fs_scalar_body_encode-2@');p.add_argument('--offset',type=lambda x:int(x,0),required=True);p.add_argument('--out',required=True);p.add_argument('--iterations',type=int,default=6);p.add_argument('--keep',type=int,default=1)
p.add_argument('--opcode-source',type=Path,default=Path(__file__).resolve().parents[2]/'src/tier0.rs',help='src/tier0.rs used to build the traced binary')
a=p.parse_args()
escape=re.search(r'^escape (\d+);',a.opcode_source.read_text(),re.M) if a.pc_stack is not None else None
escape=int(escape[1]) if escape else None
if not 1<=a.keep<=a.iterations<=128:p.error('require 1 <= keep <= iterations <= 128')
lib=ctypes.CDLL(None,use_errno=True);lib.ptrace.restype=ctypes.c_long
class Regs(ctypes.Structure):_fields_=[(n,ctypes.c_ulonglong) for n in 'r15 r14 r13 r12 rbp rbx r11 r10 r9 r8 rax rcx rdx rsi rdi orig_rax rip cs eflags rsp ss fs_base gs_base ds es fs gs'.split()]
def ptrace(op,pid,addr=0,data=0):
 ctypes.set_errno(0);r=lib.ptrace(op,pid,ctypes.c_void_p(addr),data if not isinstance(data,int) else ctypes.c_void_p(data))
 if r==-1 and ctypes.get_errno():raise OSError(ctypes.get_errno(),os.strerror(ctypes.get_errno()))
 return r
def regs(pid):
 r=Regs();ptrace(12,pid,0,ctypes.byref(r));return r
env=dict(os.environ,FERROSCRIPT_PERF_MAP='1',FERROSCRIPT_CACHE_DIR=str(Path(a.cache).resolve()))
if a.mode=='interp':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
with open(a.out+'.stdout','w') as log:
 child=subprocess.Popen([a.binary,'run']+(['--tiered'] if a.mode=='interp' else [])+[a.file],env=env,stdout=log,stderr=log)
 pid=child.pid;mapfile=Path(f'/tmp/perf-{pid}.map');deadline=time.monotonic()+60
 while time.monotonic()<deadline:
  if child.poll() is not None:raise RuntimeError('child exited before attach')
  if mapfile.exists():
   lines=mapfile.read_text().splitlines()
   matches=[l for l in lines if a.symbol in l]
   if matches:break
  time.sleep(.001)
 else:raise TimeoutError('symbol not loaded')
 tids=[int(t.name) for t in Path(f'/proc/{pid}/task').iterdir()]
 for tid in tids:
  ptrace(0x4206,tid,0,0x100000);ptrace(0x4207,tid);os.waitpid(tid,0x40000000)
 try:
  symbols=sorted((int(x,16),int(y,16),n) for x,y,n in (l.split(' ',2) for l in mapfile.read_text().splitlines()))
  starts=[s[0] for s in symbols];start=int(matches[0].split()[0],16);pc=start+a.offset
  word=ptrace(1,pid,pc);ptrace(4,pid,pc,(word & ~255)|204);
  for tid in tids:ptrace(7,tid)
  tid,status=os.waitpid(-1,0x40000000)
  traced=tid
  r=regs(traced)
  if r.rip!=pc+1:raise RuntimeError(f'unexpected stop {status} {r.rip:x} vs {pc:x}')
  for skipped in range(a.skip):
   ptrace(4,traced,pc,word);r.rip=pc;ptrace(13,traced,0,ctypes.byref(r))
   ptrace(9,traced);os.waitpid(traced,0)
   ptrace(4,traced,pc,(word & ~255)|204);ptrace(7,traced);os.waitpid(traced,0)
   r=regs(traced)
   if r.rip!=pc+1:raise RuntimeError('unexpected skipped breakpoint')
  ptrace(4,traced,pc,word);r.rip=pc;ptrace(13,traced,0,ctypes.byref(r))
  boundary=ptrace(1,traced,r.rsp) if a.until_return else pc
  print('entry:',hex(pc),'boundary:',hex(boundary), 'args:',hex(r.rsi),hex(r.rdx),hex(r.rcx),flush=True)
  trace=[];rounds=0;totals=[];opcodes=[];cycles=collections.deque(maxlen=a.keep)
  with open(f'/proc/{pid}/mem','rb',buffering=0) as mem:
   def opcode_at(r):
    if a.pc_stack is None:return None
    pc_value=ptrace(1,traced,r.rsp+a.pc_stack)&0xffffffff
    base_value=ptrace(1,traced,r.rsp+a.memory_stack)
    word=ptrace(1,traced,base_value+pc_value)
    byte=word&255
    return 256+((word>>8)&255) if byte==escape else byte
   opcodes.append(opcode_at(r))
   for i in range(100000):
    r=regs(traced)
    if trace and r.rip==boundary:
     totals.append(len(trace));rounds+=1;cycles.append(trace)
     opcodes.append(opcode_at(r))
     if rounds==a.iterations:break
     trace=[]
    index=bisect.bisect_right(starts,r.rip)-1;base,size,name=symbols[index]
    mem.seek(r.rip);code=mem.read(15).hex()
    trace.append(dict(pc=hex(r.rip),symbol=name,offset=hex(r.rip-base),bytes=code))
    ptrace(9,traced);_,status=os.waitpid(traced,0)
    if not os.WIFSTOPPED(status) or os.WSTOPSIG(status)!=signal.SIGTRAP:raise RuntimeError(f'step {status}')
   else:raise RuntimeError('iteration budget exceeded 100k steps')
  trace=[row for cycle in cycles for row in cycle]
  symbols=sorted((int(x,16),int(y,16),n) for x,y,n in (l.split(' ',2) for l in mapfile.read_text().splitlines()))
  starts=[s[0] for s in symbols]
  for row in trace:
   ip=int(row['pc'],16);base,size,name=symbols[bisect.bisect_right(starts,ip)-1]
   row.update(symbol=name,offset=hex(ip-base))
  print('iteration counts:',totals)
  Path(a.out+'.cycles').write_text(json.dumps(list(zip(opcodes,totals)))+'\n')
  Path(a.out).write_text(json.dumps(trace,indent=2)+'\n');print(f'{len(trace)} instructions',flush=True)
 finally:
  for tid in tids:
   try:
    if tid!=locals().get('traced'):ptrace(0x4207,tid);os.waitpid(tid,0x40000000)
    ptrace(17,tid)
   except OSError:pass
 child.wait(timeout=120)
