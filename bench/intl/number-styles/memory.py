#!/usr/bin/env python3
"""Snapshot RssAnon after each operation, retaining all formatter objects.
Child PID is recorded directly from Popen; no process/name/cgroup signalling.
"""
import argparse,json,pathlib,subprocess,tempfile,time
p=argparse.ArgumentParser();p.add_argument('offscript');p.add_argument('--out',required=True);p.add_argument('--sequence',default='decimal,currency,unit');a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3]
options = {'decimal': {'style':'decimal'}, 'currency': {'style':'currency','currency':'USD'}, 'unit': {'style':'unit','unit':'kilometer'}}
options.update(byte={'style':'unit','unit':'byte'},compound={'style':'unit','unit':'byte-per-second'},range={'style':'unit','unit':'byte-per-second'})
script="async function main() { const kept=[];print('start');await new Promise(r=>setTimeout(r,250));\n"
for style in a.sequence.split(','):
 operation='formatRange(1234.5,2345.6)' if style=='range' else 'format(1234.5)'
 script+=f"kept.push(new Intl.NumberFormat('en-US',{json.dumps(options[style])}));print(kept[kept.length-1].{operation});print('{style}');await new Promise(r=>setTimeout(r,250));\n"
script+="print(kept.map(f=>f.format(1)).join('|'));}main();"

results=[]
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-number-memory-') as tmp:
 path=pathlib.Path(tmp)/'memory.js';path.write_text(script)
 subprocess.run([a.offscript,'run',str(path)],check=True,stdout=subprocess.DEVNULL,timeout=180)
 for n in range(5):
  proc=subprocess.Popen([a.offscript,'run',str(path)],text=True,stdout=subprocess.PIPE)
  stages={'pid':proc.pid}
  for line in proc.stdout:
   stage=line.strip()
   if stage not in ['start']+a.sequence.split(','):continue
   # The output occurs after formatting temporaries have been released. Wait
   # inside the script's timer pause before reading current anonymous memory.
   time.sleep(.1)
   status=pathlib.Path(f'/proc/{proc.pid}/status').read_text()
   anon=next(int(x.split()[1]) for x in status.splitlines() if x.startswith('RssAnon:'))
   stages[stage]=anon*1024
  if proc.wait(timeout=180):raise RuntimeError('Offscript failed')
  results.append(stages)
pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n')
print(json.dumps(results,indent=2))
