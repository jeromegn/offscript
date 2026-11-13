#!/usr/bin/env python3
"""Compare every UTF-8 output byte and progress record with Node, in three modes."""
import argparse,ast,json,os,subprocess
from pathlib import Path
p=argparse.ArgumentParser();p.add_argument('--binary',required=True);p.add_argument('--label',required=True);p.add_argument('--out',required=True);a=p.parse_args()
module=ast.parse(Path('bench/generic-loop/generate.py').read_text())
encoder=next(ast.literal_eval(n.value) for n in module.body if isinstance(n,ast.Assign) and any(isinstance(t,ast.Name) and t.id=='encoder' for t in n.targets))
source=encoder+r'''
const texts = ['', 'abc', '\u007f\u0080\u07ff\u0800\uffff', 'abé€😀xy', '\ud800', '\udc00', '\ud800x', '\ud800\ud800', '\udfff\udbff\udfff'];
for (let warm = 0; warm < 40; warm++) encode('abc', new Uint8Array(12));
for (let t = 0; t < texts.length; t++) {
  for (let length = 0; length <= texts[t].length * 4 + 1; length++) {
    const bytes = new Uint8Array(length);
    const result = encode(texts[t], bytes);
    console.log(t + ':' + length + ':' + result.read + ':' + result.written + ':' + Array.from(bytes).join(','));
  }
}
'''
driver=Path('target/generic-loop/drivers/validate-utf8.js');driver.write_text(source)
expected=subprocess.check_output(['/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node',str(driver)],text=True)
with open(a.out,'w') as out:
 for mode in ['native','tiered','interp']:
  cache=Path('target/generic-loop/cache')/a.label/mode/driver.name;cache.mkdir(parents=True,exist_ok=True);cache.chmod(0o700)
  env=dict(os.environ,FERROSCRIPT_CACHE_DIR=str(cache.resolve()));args=[a.binary,'run']
  if mode!='native':args+=['--tiered']
  if mode=='tiered':env['FERROSCRIPT_TIER_DETERMINISTIC']='1'
  if mode=='interp':env['FERROSCRIPT_TIER_THRESHOLD']='inf'
  for rep in [-1,0]:
   result=subprocess.run(['timeout','180','taskset','-c','22']+args+[str(driver)],env=env,capture_output=True,text=True,check=True)
   assert result.stdout==expected,(mode,rep,'UTF-8 bytes differ from Node')
  row=dict(mode=mode,cases=len(expected.splitlines()),match=True,load=Path('/proc/loadavg').read_text().strip());out.write(json.dumps(row)+'\n');print(json.dumps(row),flush=True)
