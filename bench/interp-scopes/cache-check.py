#!/usr/bin/env python3
"""Exercise switch identity and rejection of a pre-layout deferred record."""
import argparse,hashlib,json,os,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--old-record',type=Path,required=True);p.add_argument('--file',required=True);p.add_argument('--cache',type=Path,required=True);a=p.parse_args()
a.cache.mkdir(parents=True,exist_ok=False);a.cache.chmod(0o700)
env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(a.cache.resolve()),FERROSCRIPT_TIER_THRESHOLD='inf')
for key in ['FERROSCRIPT_TIMINGS','FERROSCRIPT_TIER0_SCOPE_STATS','FERROSCRIPT_TIER_DETERMINISTIC']:env.pop(key,None)
def run(setting):
 env['FERROSCRIPT_TIER0_BLOCK_SLOTS']=setting
 return subprocess.check_output(['timeout','300',a.binary,'run','--tiered',a.file],env=env,text=True)
off=run('0');before=set(a.cache.rglob('*.tier0-bodies'));on=run('1');after=set(a.cache.rglob('*.tier0-bodies'))
assert off==on and len(before)==1 and len(after-before)==1
record=(after-before).pop();old=a.old_record.read_bytes();assert old[:8]==b'fsbody1\0'
record.write_bytes(old);again=run('1');fresh=record.read_bytes()
assert again==on and fresh[:8]==b'fsbody3\0' and fresh!=old
print(json.dumps(dict(off_record=next(iter(before)).name,on_record=record.name,old_magic=old[:8].hex(),new_magic=fresh[:8].hex(),new_record_bytes=len(fresh),stdout_sha256=hashlib.sha256(on.encode()).hexdigest(),result='pass'),indent=2))
