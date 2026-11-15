#!/usr/bin/env python3
import pathlib,subprocess,re,sys,json,os
root=pathlib.Path('target/web-crypto/wpt/WebCryptoAPI').resolve();out=root.parent/'runs';out.mkdir(exist_ok=True)
files=sys.argv[1:] or ['getRandomValues.any.js','randomUUID.https.any.js']
results=[]
for name in files:
 p=root/name;data=p.read_text();pre=''
 if name=='import_export/symmetric_importKey.https.any.js':
  allowed=os.environ.get('WEB_CRYPTO_WPT_ALGORITHMS','HMAC,AES-CTR,AES-CBC,AES-GCM,AES-KW,HKDF,PBKDF2,ECDSA,ECDH,Ed25519,X25519,RSASSA-PKCS1-v1_5,RSA-PSS,RSA-OAEP').split(',')
  data=re.sub(r'runTests\("([^"]+)"\);',lambda m:m[0] if m[1] in allowed else '',data)
 if name=='wrapKey_unwrapKey/wrapKey_unwrapKey.https.any.js':
  selected=os.environ.get('WEB_CRYPTO_WPT_ALGORITHMS','HMAC,AES-CTR,AES-CBC,AES-GCM,AES-KW,HKDF,PBKDF2,ECDSA,ECDH,Ed25519,X25519,RSASSA-PKCS1-v1_5,RSA-PSS,RSA-OAEP').split(',')
  marker='    // Import all the keys needed, then iterate over all combinations'
  data=data.replace(marker,'    const selectedAlgorithms='+json.dumps(selected)+';\n    wrappingKeysParameters=wrappingKeysParameters.filter(x=>selectedAlgorithms.includes(x.name));\n    keysToWrapParameters=keysToWrapParameters.filter(x=>selectedAlgorithms.includes(x.algorithm.name));\n'+marker)
 for resource in re.findall(r'^// META: script=(.*)$',data,re.M):
  if resource=='/common/subset-tests.js':continue
  if resource.startswith('/'):raise RuntimeError(resource)
  pre+=(p.parent/resource).read_text()+'\n'
 source=pathlib.Path('benchmarks/web-crypto/wpt-shim.js').read_text()+'\n'+pre+'\n'+data+'\nfinish();\n'
 script=out/(name.replace('/','-')+'.js');script.write_text(source)
 env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(out/'cache'))
 r=subprocess.run(['target/test262/ferroscript','run','--tiered',str(script)],env=env,text=True,capture_output=True,timeout=int(os.environ.get('WEB_CRYPTO_WPT_TIMEOUT','180')))
 script.with_suffix('.log').write_text(r.stdout+r.stderr)
 m=re.search(r'RESULT (\d+) (\d+)',r.stdout)
 result={'file':name,'exit':r.returncode,'passes':int(m[1]) if m else 0,'failures':int(m[2]) if m else None};results.append(result);print(json.dumps(result),flush=True);(out/'results.json').write_text(json.dumps(results,indent=2)+'\n')
(out/'results.json').write_text(json.dumps(results,indent=2)+'\n')
