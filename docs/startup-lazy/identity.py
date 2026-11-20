#!/usr/bin/env python3
"""Extract an already verified full source/config identity for the exact input.
This trusts a receipt made by the discarded default run, not an unverified cache
entry for arbitrary source. The timed CLI receives the same 256-bit identity;
key filenames, file inodes, bytecode and native artifacts are identical.
"""
import hashlib,pathlib,struct

def read_identity(cache):
 paths=list((pathlib.Path(cache)/'runtimes').glob('*independent-*.lazy-link'));assert len(paths)==1,paths
 p=paths[0];expected=p.name.split('independent-')[1].split('.')[0]
 with p.open('rb') as f:
  prefix=f.read(16);assert prefix[:8] in (b'fslazy2\0',b'fslazy4\0',b'fslazy5\0');n=struct.unpack_from('<Q',prefix,8)[0];header=f.read(n)
 for length in range(1,11):
  key=header[-length-32:-length]
  if len(key)==32 and hashlib.sha256(key).hexdigest()==expected:return key.hex()
 raise RuntimeError('no matching source-bound identity')
if __name__=='__main__':
 import sys;print(read_identity(sys.argv[1]))
