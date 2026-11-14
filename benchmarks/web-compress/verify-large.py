#!/usr/bin/env python3
"""Full-byte validation outside timed workloads; generated scripts stay in target/."""
import argparse,pathlib,subprocess,os,re,json
p=argparse.ArgumentParser();p.add_argument('--perf',default='target/web-compress/perf-final-code');p.add_argument('--out',default='target/web-compress/verify-large');p.add_argument('--cpu',default='18');a=p.parse_args()
root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True);rows=[]
for format in ['deflate','deflate-raw','gzip','brotli']:
 for kind in ['text','random']:
  for operation in ['roundtrip','reverse']:
   name=f'{format}-{kind}-67108864-65536-{operation}'
   source=(pathlib.Path(a.perf)/(name+'-1.js')).read_text()
   assert 'async function drain(stream) {' in source and 'if(r.done)break;if(first<0)' in source
   source=source.replace('async function drain(stream) {','async function drain(stream, verify=false) {const expected=pattern,mask=pattern.length-1;')
   source=source.replace('if(r.done)break;if(first<0)', "if(r.done)break;if(verify){const value=r.value;for(let i=0;i<value.length;i++){if(value[i]!==expected[(total+i)&mask])throw new Error('output byte '+(total+i));}}if(first<0)")
   source=source.replace('return drain(output);','return drain(output,true);')
   source=source.replace('output=output.pipeThrough(new DecompressionStream(format)).pipeThrough(new CompressionStream(format));','output=output.pipeThrough(new DecompressionStream(format)).pipeThrough(new CompressionStream(format)).pipeThrough(new DecompressionStream(format));')
   source=re.sub(r'iteration<\(true \? \d+ : 0\)', 'iteration<(true ? 1 : 0)', source)
   path=root/(name+'.js');path.write_text(source)
   result=subprocess.run(['taskset','-c',a.cpu,'target/test262/ferroscript','run',str(path)],env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(root/'cache')),capture_output=True,text=True,timeout=300)
   path.with_suffix('.log').write_text(result.stdout+result.stderr)
   row=dict(format=format,kind=kind,operation=operation,bytes=67108864,passed=result.returncode==0 and 'BENCH 67108864 ' in result.stdout)
   rows.append(row);print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
   if not row['passed']:raise RuntimeError(result.stdout+result.stderr)
