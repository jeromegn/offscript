#!/usr/bin/env python3
"""Fetch pinned WebCrypto conformance inputs only into target/."""
import pathlib,subprocess,json,concurrent.futures,hashlib
root=pathlib.Path('target/web-crypto/wpt');root.mkdir(parents=True,exist_ok=True)
def fetch(url,path):
 subprocess.run(['curl','-fLsS','--retry','2','--max-time','60',url,'-o',str(path)],check=True)
rev='33926aca0f4313541f0ac5d67d4a4ab949d50b16'
fetch(f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{rev}',root/'root.json')
sha=next(x['sha'] for x in json.loads((root/'root.json').read_text())['tree'] if x['path']=='WebCryptoAPI')
fetch(f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{sha}?recursive=1',root/'tree.json')
entries=[x for x in json.loads((root/'tree.json').read_text())['tree'] if x['type']=='blob']
def item(x):
 p=root/'WebCryptoAPI'/x['path'];p.parent.mkdir(parents=True,exist_ok=True)
 fetch(f'https://raw.githubusercontent.com/web-platform-tests/wpt/{rev}/WebCryptoAPI/{x["path"]}',p)
 b=p.read_bytes();assert hashlib.sha1(b'blob '+str(len(b)).encode()+b'\0'+b).hexdigest()==x['sha']
with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:list(pool.map(item,entries))
print(rev,len(entries))
