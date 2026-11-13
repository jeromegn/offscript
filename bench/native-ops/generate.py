#!/usr/bin/env python3
"""Additional isolated operation probes; generic family drivers use generate.py."""
from pathlib import Path
out=Path('target/native-ops/drivers');out.mkdir(parents=True,exist_ok=True)
for suffix,n in [('n',262144),('0',0)]:
 (out/f'length.{suffix}.js').write_text('''function count(a) { let n=0; for(let i=0;i<a.length;i++) n++; return n; }
let a=new Uint8Array(262144),sum=0;
for(let j=0;j<2;j++) sum+=count(new Uint8Array(1));
''' + f'if ({n}) sum+=count(a);\nconsole.log("BENCH "+sum);\n')
