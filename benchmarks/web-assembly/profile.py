#!/usr/bin/env python3
"""Profile original call probes at a fixed instruction period; keep annotated paths.

Build the binary separately with scripts/agent-cargo.sh. No downloaded sources.
All generated scripts, native artifacts and perf maps remain under target/.
"""
from pathlib import Path
import argparse,hashlib,importlib.util,subprocess,os,json,re
parser=argparse.ArgumentParser(description=__doc__)
parser.add_argument('--binary',default='target/release/ferroscript')
parser.add_argument('--out',default='target/web-assembly-profile')
parser.add_argument('--cpu',default='6')
parser.add_argument('--period',type=int,default=20000003)
parser.add_argument('--source',help='Use an original call-matrix input (work function), replacing only its top-level timing driver')
a=parser.parse_args()
p=Path('scripts/bench-web-assembly.py');sp=importlib.util.spec_from_file_location('bench',p);b=importlib.util.module_from_spec(sp);sp.loader.exec_module(b)
out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
binary=Path(a.binary).resolve()
(out/'conditions.json').write_text(json.dumps({'binary':str(binary),'sha256':hashlib.file_digest(open(binary,'rb'),'sha256').hexdigest(),'cpu':a.cpu,'period':a.period,'delay_ms':1000,'load':list(os.getloadavg())},indent=2)+'\n')
for mode,warm,n in [('native',100,500000000),('tier2-second',1,200000000),('tier2-steady',100,500000000)]:
 f=out/f'{mode}.js'
 if a.source:
  source=Path(a.source).read_text()
  # Preserve the measured driver's global names, warmup shape and timing
  # calls. Removing them changes global-record/layout decisions in the body.
  source,changed=re.subn(r'var answer=work\(\d+\)',f'var answer=work({n})',source)
  if changed!=1:raise ValueError('Expected exactly one call-matrix timed driver')
  if mode=='tier2-second':source=re.sub(r'w<\d+;', 'w<1;',source)
  f.write_text(source)
 else:f.write_text(b.ENCODER+b.CALLS+f'\nfor(var w=0;w<{warm};w++)exportLoop(10000);console.log(exportLoop({n}));\n')
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out.resolve()/'cache'),FERROSCRIPT_PERF_MAP='1',FERROSCRIPT_WASM_ADAPTER_DUMP=str(out/'adapters'))
 for key in ['FERROSCRIPT_TIER_THRESHOLD','FERROSCRIPT_LAZY']:env.pop(key,None)
 if mode!='native':env['FERROSCRIPT_TIER_THRESHOLD']='2'
 base=[str(binary),'run',str(f.resolve())]+(['--tiered']if mode!='native' else [])
 scope=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','180','taskset','-c',a.cpu]
 print('warm',mode,flush=True)
 with(out/f'{mode}-warm.log').open('w')as log:r=subprocess.run(scope+base,env=env,stdout=log,stderr=subprocess.STDOUT)
 if r.returncode:raise SystemExit(r.returncode)
 print('profile',mode,flush=True)
 with(out/f'{mode}.log').open('w')as log:r=subprocess.run(scope+['perf','record','--delay','1000','-e','instructions:u','-c',str(a.period),'-o',str(out/f'{mode}.data'),'--']+base,env=env,stdout=log,stderr=subprocess.STDOUT)
 if r.returncode:raise SystemExit(r.returncode)
 with(out/f'{mode}.report').open('w')as log:subprocess.run(['perf','report','--stdio','--no-children','--sort','symbol','-i',str(out/f'{mode}.data')],stdout=log,stderr=subprocess.STDOUT)
# Keep the exact native machine-code paths beside the samples. All files are
# locally generated private runtime artifacts; no suite or third-party source.
for file in [*(out/'cache').rglob('*.cwasm'),*(out/'adapters').glob('*.cwasm')]:
 data=file.read_bytes()
 if data[:4]!=b'\x7fELF':continue
 r=subprocess.run(['objdump','-t',str(file)],capture_output=True,text=True)
 names=[line.split()[-1]for line in r.stdout.splitlines()if '.text' in line and (file.parent.name=='adapters' or any('::'+n in line for n in ['fs_call_scalar2_split','fs_web_wasm_fast_number','fs_web_asm_call_ii_i','fs_scalar_body_fs_web_asm_exported_fast_ii_i','fs_call_scalar_explicit','fs_scalar_body_work-','fs_web_asm_call_ii_store','fs_read_method_at','fs_box_number','fs_number_int32','fs_call_enter','fs_call_leave']))]
 for name in names:
  target=out/((file.stem+'-' if file.parent.name=='adapters' else '')+name.split('::')[-1]+'.asm')
  if target.exists():continue
  r=subprocess.run(['objdump','-d','--disassemble='+name,str(file)],capture_output=True,text=True);target.write_text(r.stdout)
print('done',flush=True)
