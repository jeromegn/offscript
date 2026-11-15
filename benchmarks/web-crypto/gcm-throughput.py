#!/usr/bin/env python3
"""AES-GCM matrix: warm N-minus-zero instructions and CPU time, original driver."""
import pathlib,subprocess,os,json,argparse
p=argparse.ArgumentParser();p.add_argument('--out',required=True);p.add_argument('--binary',default='target/test262/ferroscript');p.add_argument('--label',default='rust');p.add_argument('--node',action='store_true');p.add_argument('--repeats',type=int,default=3);p.add_argument('--sizes',nargs='+',type=int,default=[1024,1048576]);p.add_argument('--ivs',nargs='+',type=int,default=[12,16]);p.add_argument('--tags',nargs='+',type=int,default=[128,32,64]);a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
engines=[('node',[node])] if a.node else [(a.label,[str(pathlib.Path(a.binary).resolve()),'run','--tiered'])]
rows=[]
for size in a.sizes:
 for iv in a.ivs:
  for tag in a.tags:
   for operation in ['encrypt','decrypt']:
    name=f'{operation}-{size}-iv{iv}-tag{tag}';calls=4096 if size<=1024 else 100
    setup=f"const x=new Uint8Array({size}),a={{name:'AES-GCM',iv:new Uint8Array({iv}),tagLength:{tag}}},k=await crypto.subtle.importKey('raw',new Uint8Array(16),'AES-GCM',false,['encrypt','decrypt']);"
    if operation=='decrypt':setup+='const c=await crypto.subtle.encrypt(a,k,x);'
    work=f"await crypto.subtle.{operation}(a,k,{'c' if operation=='decrypt' else 'x'});"
    paths={}
    for count in [0,calls]:
     f=root/f'{name}-{count}.js';f.write_text('(async()=>{'+setup+f'for(let i=0;i<{count};i++){{'+work+'}console.log("done");})();\n');paths[count]=f
    for label,cmd in engines:
     env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/f'cache-{label}'))
     for f in paths.values():subprocess.run(cmd+[str(f)],env=env,check=True,stdout=subprocess.DEVNULL,timeout=180)
     for rep in range(a.repeats):
      samples={}
      for count,f in paths.items():
       stat=root/f'{name}-{label}-{rep}-{count}.perf';r=subprocess.run(['taskset','-c','16','perf','stat','-x,','-e','instructions:u,task-clock','-o',str(stat),*cmd,str(f)],env=env,capture_output=True,text=True,timeout=180)
       if r.returncode or r.stdout!='done\n':raise RuntimeError(r.stdout+r.stderr)
       values={}
       for line in stat.read_text().splitlines():
        c=line.split(',')
        if len(c)>2 and c[2] in ['instructions:u','task-clock']:values[c[2]]=float(c[0])
       samples[count]=values
      row={'operation':operation,'bytes':size,'iv_bytes':iv,'tag_bits':tag,'engine':label,'rep':rep,'calls':calls,'instructions_per_call':(samples[calls]['instructions:u']-samples[0]['instructions:u'])/calls,'cpu_us_per_call':(samples[calls]['task-clock']-samples[0]['task-clock'])*1000/calls,'samples':samples};rows.append(row);print(json.dumps(row),flush=True)
      (root/f'{a.label if not a.node else "node"}-results.json').write_text(json.dumps(rows,indent=2)+'\n')
