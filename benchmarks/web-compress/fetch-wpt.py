#!/usr/bin/env python3
"""Fetch public Compression WPT only into target/, verifying Git blob hashes."""
import json,pathlib,subprocess,hashlib,argparse
root=pathlib.Path('target/web-streams/wpt'); root.mkdir(parents=True,exist_ok=True)
audit=pathlib.Path('target/web-compress');audit.mkdir(parents=True,exist_ok=True)
def get(url):return subprocess.check_output(['curl','-fLsS','--retry','2','--max-time','60',url])
parser=argparse.ArgumentParser();parser.add_argument('--revision');args=parser.parse_args()
revision=args.revision or json.loads(get('https://api.github.com/repos/web-platform-tests/wpt/commits/master'))['sha']
top=json.loads(get(f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{revision}'))
sha=next(x['sha'] for x in top['tree'] if x['path']=='compression')
tree=json.loads(get(f'https://api.github.com/repos/web-platform-tests/wpt/git/trees/{sha}?recursive=1'))
entries=[]
for row in tree['tree']:
 if row['type']!='blob':continue
 path='compression/'+row['path'];data=get(f'https://raw.githubusercontent.com/web-platform-tests/wpt/{revision}/{path}')
 if hashlib.sha1(b'blob '+str(len(data)).encode()+b'\0'+data).hexdigest()!=row['sha']:raise RuntimeError(path)
 dest=root/path;dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(data);entries.append(path)
# Other harness helpers used by the public files, never committed.
for path in ['common/sab.js','resources/testharness.js','resources/idlharness.js','interfaces/compression.idl','interfaces/streams.idl','media/foo.vtt','media/test-av-384k-44100Hz-1ch-320x240-30fps-10kfr.webm']:
 dest=root/path;dest.parent.mkdir(parents=True,exist_ok=True);dest.write_bytes(get(f'https://raw.githubusercontent.com/web-platform-tests/wpt/{revision}/{path}'))
(audit/'wpt-fetch.json').write_text(json.dumps({'revision':revision,'files':entries},indent=2)+'\n')
print(revision,len(entries))
