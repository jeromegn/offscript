#!/usr/bin/env python3
"""Fetch pinned public conformance inputs exclusively into target/."""
import json,pathlib,subprocess,concurrent.futures,hashlib
root=pathlib.Path('target/web-platform');rev='33926aca0f4313541f0ac5d67d4a4ab949d50b16'
root.mkdir(parents=True,exist_ok=True)
subprocess.run(['curl','-fLsS','--max-time','60',f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{rev}','-o',str(root/'wpt-root.json')],check=True)
trees={x['path']:x['sha'] for x in json.loads((root/'wpt-root.json').read_text())['tree'] if x['path'] in ['encoding','hr-time','html','url','urlpattern','webmessaging','streams','common']}
def tree(item):
 name,sha=item;p=root/('tree-'+name+'.json');subprocess.run(['curl','-fLsS','--max-time','60','--retry','2',f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{sha}?recursive=1','-o',str(p)],check=True);return name,json.loads(p.read_text())['tree']
with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool: data=dict(pool.map(tree,trees.items()))
files=[]
for name,entries in data.items():
 for x in entries:
  if x['type']!='blob':continue
  path=name+'/'+x['path'];dest=None
  if name=='streams' and path.endswith('.js'):dest=pathlib.Path('target/web-streams/wpt')/path
  if name=='encoding' and (path.startswith('encoding/streams/') or path.startswith('encoding/resources/')) and path.endswith('.js'):dest=pathlib.Path('target/web-streams/wpt')/path
  if name=='common' and path=='common/sab.js':dest=pathlib.Path('target/web-streams/wpt')/path
  if name in ['url','urlpattern'] and (x['path'].endswith('.any.js') or x['path'].endswith('urlpattern-hasregexpgroups-tests.js') or x['path'].endswith('.json')):
   if x['path'].endswith('urlpattern-hasregexpgroups-tests.js'):dest=pathlib.Path('target/web-url/wpt/urlpattern-tests')/pathlib.Path(x['path']).name
   elif x['path'].startswith('resources/'):dest=pathlib.Path('target/web-url/wpt')/pathlib.Path(x['path']).name
   else:dest=pathlib.Path('target/web-url/wpt')/(name+'-tests')/x['path']
  if name in ['hr-time','webmessaging'] and path.endswith(('.js','.html')):dest=pathlib.Path('target/web-global/wpt')/path
  if name=='html' and ('timers/' in path or 'navigator/' in path or 'webappapis' in path) and path.endswith(('.js','.html')):dest=pathlib.Path('target/web-global/wpt')/path
  if dest:files.append((path,dest,x['sha']))
def fetch(item):
 path,dest,sha=item;dest.parent.mkdir(parents=True,exist_ok=True)
 def matches():
  if not dest.exists():return False
  data=dest.read_bytes()
  return hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()==sha
 if not matches():subprocess.run(['curl','-fLsS','--max-time','30','--retry','2',f'https://raw.githubusercontent.com/web-platform-tests/wpt/{rev}/{path}','-o',str(dest)],check=True)
 if not matches():raise RuntimeError('WPT blob hash mismatch: '+path)
 return path
with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
 for i,path in enumerate(pool.map(fetch,files)):
  if i%100==0:print(i,len(files),path,flush=True)
print('fetched',len(files))

path='workers/interfaces/WorkerGlobalScope/self.any.js'
dest=pathlib.Path('target/web-global/wpt')/path;dest.parent.mkdir(parents=True,exist_ok=True)
subprocess.run(['curl','-fLsS','--max-time','30',f'https://raw.githubusercontent.com/web-platform-tests/wpt/{rev}/{path}','-o',str(dest)],check=True)
