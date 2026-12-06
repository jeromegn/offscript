#!/usr/bin/env python3
"""Warm instruction/time N-minus-zero call costs, same driver in Node and Offscript."""
import pathlib,subprocess,os,json,re,statistics,argparse
p=argparse.ArgumentParser();p.add_argument('--group',default='random');p.add_argument('--repeats',type=int,default=3);p.add_argument('--out',default='target/web-crypto/throughput');a=p.parse_args();root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
node='/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'
ops={
'ecdsaSign':("const x=new Uint8Array(32),a={name:'ECDSA',hash:'SHA-256'},k=await crypto.subtle.generateKey({name:'ECDSA',namedCurve:'P-256'},false,['sign','verify']);","await crypto.subtle.sign(a,k.privateKey,x);",1000),
'ecdsaVerify':("const x=new Uint8Array(32),a={name:'ECDSA',hash:'SHA-256'},k=await crypto.subtle.generateKey({name:'ECDSA',namedCurve:'P-256'},false,['sign','verify']),sig=await crypto.subtle.sign(a,k.privateKey,x);","await crypto.subtle.verify(a,k.publicKey,sig,x);",1000),
'random16':('const x=new Uint8Array(16);','crypto.getRandomValues(x);',20000),
'random65536':('const x=new Uint8Array(65536);','crypto.getRandomValues(x);',1000),
'uuid':('','crypto.randomUUID();',20000),
'digest64':('const x=new Uint8Array(64);',"await crypto.subtle.digest('SHA-256',x);",10000),
'digest1024':('const x=new Uint8Array(1024);',"await crypto.subtle.digest('SHA-256',x);",10000),
'digest1048576':('const x=new Uint8Array(1048576);',"await crypto.subtle.digest('SHA-256',x);",100),
'aes1024':("const x=new Uint8Array(1024),a={name:'AES-GCM',iv:new Uint8Array(12)},k=await crypto.subtle.generateKey({name:'AES-GCM',length:128},false,['encrypt']);","await crypto.subtle.encrypt(a,k,x);",10000),
'aes1048576':("const x=new Uint8Array(1048576),a={name:'AES-GCM',iv:new Uint8Array(12)},k=await crypto.subtle.generateKey({name:'AES-GCM',length:128},false,['encrypt']);","await crypto.subtle.encrypt(a,k,x);",100),
'hmac1024':("const x=new Uint8Array(1024),k=await crypto.subtle.importKey('raw',new Uint8Array(32),{name:'HMAC',hash:'SHA-256'},false,['sign']);","await crypto.subtle.sign('HMAC',k,x);",10000),
}
selected=['random16','random65536','uuid'] if a.group=='random' else ['aes1024','aes1048576'] if a.group=='aes' else ['ecdsaSign','ecdsaVerify'] if a.group=='curves' else ['digest64','digest1024','digest1048576','hmac1024']
rows=[]
for name in selected:
 setup,work,n=ops[name]; paths={}
 for count in [0,n]:
  f=root/f'{name}-{count}.js';f.write_text('(async function(){'+setup+f'for(let i=0;i<{count};i++){{'+work+'}console.log("done");})();\n');paths[count]=f
 for engine,cmd in [('offscript',['target/test262/offscript','run','--tiered']),('node',[node])]:
  env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(root/'cache'))
  for f in paths.values():subprocess.run(cmd+[str(f)],env=env,check=True,stdout=subprocess.DEVNULL,timeout=180)
  for rep in range(a.repeats):
   samples={}
   for count,f in paths.items():
    stat=root/f'{name}-{engine}-{rep}-{count}.perf'
    r=subprocess.run(['taskset','-c','16','perf','stat','-x,','-e','instructions:u,task-clock','-o',str(stat),*cmd,str(f)],env=env,capture_output=True,text=True,timeout=180)
    if r.returncode or r.stdout!='done\n':raise RuntimeError(r.stdout+r.stderr)
    values={}
    for line in stat.read_text().splitlines():
     c=line.split(',')
     if len(c)>2 and c[2] in ['instructions:u','task-clock']:values[c[2]]=float(c[0])
    samples[count]=values
   row={'name':name,'engine':engine,'rep':rep,'calls':n,'instructions_per_call':(samples[n]['instructions:u']-samples[0]['instructions:u'])/n,'cpu_us_per_call':(samples[n]['task-clock']-samples[0]['task-clock'])*1000/n,'samples':samples};rows.append(row);print(json.dumps(row),flush=True)
   (root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
