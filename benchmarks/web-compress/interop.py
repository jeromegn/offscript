#!/usr/bin/env python3
"""Cross-engine compressed-byte interoperability, using original seeded data."""
import pathlib,subprocess,os,json,base64,argparse
p=argparse.ArgumentParser();p.add_argument('--out',default='target/web-compress/interop');a=p.parse_args();root=pathlib.Path(a.out).resolve();root.mkdir(parents=True,exist_ok=True)
engines={'offscript':['target/test262/offscript','run'],'node':['/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node']}
preparation='''
const input=new Uint8Array(65536);let seed=305419896;
const text=new TextEncoder().encode('Cross-engine compression bytes: hello world!\\n');
for(let i=0;i<input.length;i++){if(kind==='text')input[i]=text[i%text.length];else{seed^=seed<<13;seed^=seed>>>17;seed^=seed<<5;input[i]=seed&255;}}
function source(bytes){let at=0;return new ReadableStream({pull(c){if(at===bytes.length){c.close();return;}const end=Math.min(at+1024,bytes.length);c.enqueue(bytes.subarray(at,end));at=end;}});}
'''
rows=[]
for format in ['deflate','deflate-raw','gzip','brotli']:
 for kind in ['text','random']:
  prep=f'const format={json.dumps(format)},kind={json.dumps(kind)};\n'+preparation
  producer=root/f'{format}-{kind}-produce.js';producer.write_text(prep+'''
(async()=>{const reader=source(input).pipeThrough(new CompressionStream(format)).getReader(),chunks=[];let n=0;
for(;;){const r=await reader.read();if(r.done)break;chunks.push(r.value);n+=r.value.length;}
const output=new Uint8Array(n);let at=0;for(let i=0;i<chunks.length;i++){output.set(chunks[i],at);at+=chunks[i].length;}
console.log('DATA',typeof Buffer==='function'?Buffer.from(output).toString('base64'):output.toBase64());
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
''')
  for producing,command in engines.items():
   env=dict(os.environ,OFFSCRIPT_CACHE_DIR=str(root/'cache'))
   r=subprocess.run(command+[str(producer)],env=env,capture_output=True,text=True,timeout=300,check=True)
   encoded=r.stdout.strip().removeprefix('DATA ');base64.b64decode(encoded,validate=True)
   other='node' if producing=='offscript' else 'offscript';consumer=root/f'{format}-{kind}-{producing}-consume.js'
   consumer.write_text(prep+f'const encoded={json.dumps(encoded)};\n'+'''
const compressed=typeof Buffer==='function'?Buffer.from(encoded,'base64'):Uint8Array.fromBase64(encoded);
(async()=>{const reader=source(compressed).pipeThrough(new DecompressionStream(format)).getReader();let at=0;
for(;;){const r=await reader.read();if(r.done)break;for(let i=0;i<r.value.length;i++){if(r.value[i]!==input[at+i])throw new Error('byte mismatch');}at+=r.value.length;}
if(at!==input.length)throw new Error('length mismatch');console.log('INTEROP',at);
})().catch(e=>{console.log('FAIL',e.name,e.message);throw e;});
''')
   r=subprocess.run(engines[other]+[str(consumer)],env=env,capture_output=True,text=True,timeout=300)
   consumer.with_suffix('.log').write_text(r.stdout+r.stderr)
   row=dict(format=format,kind=kind,producer=producing,consumer=other,passed=r.returncode==0 and r.stdout.strip()=='INTEROP 65536');rows.append(row);print(json.dumps(row),flush=True);(root/'results.json').write_text(json.dumps(rows,indent=2)+'\n')
   if not row['passed']:raise RuntimeError(r.stdout+r.stderr)
