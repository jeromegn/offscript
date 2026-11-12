import pathlib,subprocess,json,re,struct
R=pathlib.Path(__file__).resolve().parent
info=json.loads((R/'tiered-baseline-previous-after.json').read_text());rows=[]
# A successful guard follows fall-through branches to its first ret.
for label,root,name in [('before',pathlib.Path('target/direct-calls/cache/budget-delivery/runtimes'),'fs_local_method_agnostic_target'),('after',R/'regression-tiered/runtimes','fs_local_direct_agnostic_target')]:
 for p in root.glob('unit-*.cwasm'):
  syms=subprocess.check_output(['objdump','-t',str(p)],text=True);match=next((s for s in syms.splitlines() if s.endswith('::'+name)),None)
  if not match:continue
  symbol=match.split()[-1];dis=subprocess.check_output(['objdump','-d','--no-show-raw-insn','--disassemble='+symbol,str(p)],text=True);(R/f'guard-{label}.txt').write_text(dis)
  instructions=[]
  for line in dis.splitlines():
   if re.match(r'^\s+[0-9a-f]+:\s',line):
    instructions.append(line.strip())
    if line.split()[-1]=='ret':break
  rows.append(dict(label=label,file=str(p),symbol=symbol,bytes=int(match.split()[-2],16),successful_instructions=len(instructions),path=instructions));break
(R/'guards.json').write_text(json.dumps(rows,indent=2)+'\n')
def text_size(p):
 b=p.read_bytes();off=struct.unpack_from('<Q',b,40)[0];size,n,names_id=struct.unpack_from('<HHH',b,58);headers=[struct.unpack_from('<IIQQQQIIQQ',b,off+i*size) for i in range(n)];h=headers[names_id];names=b[h[4]:h[4]+h[5]]
 for h in headers:
  if names[h[0]:].split(b'\0')[0]==b'.text':return h[5]
 raise ValueError(p)
sizes={}
for label,binary in info['binaries'].items():
 root=R/'cache'/f'zoo-richards-tiered-{label}-{binary["sha256"][:12]}'/'runtimes';items={}
 for p in root.glob('*.cwasm'):
  if p.name.startswith('runtime-v15-'):items['main']={'bytes':text_size(p),'file':str(p)}
  elif p.name.startswith('runtime-tier0-entry'):items['tier0_entry']={'bytes':text_size(p),'file':str(p)}
  elif p.name.startswith('runtime-engine-regex'):items['regex']={'bytes':text_size(p),'file':str(p)}
 sizes[label]=items
(R/'runtime-text.json').write_text(json.dumps(sizes,indent=2)+'\n')
# Record the actual table call in Richards and verify no adapter remains.
root=R/'cache'/f'zoo-richards-tiered-after-{info["binaries"]["after"]["sha256"][:12]}'/'runtimes';evidence=[]
for p in root.glob('unit-*.cwasm'):
 syms=subprocess.check_output(['objdump','-t',str(p)],text=True)
 assert 'fs_external_body_' not in syms,p
 for line in syms.splitlines():
  if 'fs_scalar_body_function' in line and any(at in line for at in ['@0.21648~','@0.28189~']):
   symbol=line.split()[-1];dis=subprocess.check_output(['objdump','-d','--no-show-raw-insn','--disassemble='+symbol,str(p)],text=True)
   name='external-caller-'+str(len(evidence))+'.txt';(R/name).write_text(dis);evidence.append(dict(file=str(p),symbol=symbol,disassembly=name))
(R/'external-code.json').write_text(json.dumps({'external_adapter_symbols':0,'callers':evidence},indent=2)+'\n')
print(json.dumps({'guards':[(r['label'],r['successful_instructions'],r['bytes']) for r in rows],'runtime_text':sizes,'external_callers':len(evidence)},indent=2))
