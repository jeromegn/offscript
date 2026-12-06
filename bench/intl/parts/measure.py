#!/usr/bin/env python3
"""Whole-process perf instructions on CPU 2; paired call-count differences.
Run inside the documented foreground scope. JSON retains every raw sample.
"""
import argparse,json,pathlib,re,statistics,subprocess,tempfile
p=argparse.ArgumentParser();p.add_argument('offscript');p.add_argument('--out',required=True);p.add_argument('--parts',default='locale,values,displayNames,grapheme,word,sentence,duration,digital');p.add_argument('--repeats',type=int,default=5);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3]
probes={
 'locale':('const f=new Intl.Locale("en-US");','f.getWeekInfo()'),
 'values':('', 'Intl.supportedValuesOf("currency")'),
 'displayNames':('const f=new Intl.DisplayNames("en",{type:"language"});','f.of("fr-CA")'),
 'grapheme':('const f=new Intl.Segmenter("en",{granularity:"grapheme"});','Array.from(f.segment("Café 👨‍👩‍👧‍👦!"))'),
 'word':('const f=new Intl.Segmenter("en",{granularity:"word"});','Array.from(f.segment("Hello, world! 123."))'),
 'sentence':('const f=new Intl.Segmenter("en",{granularity:"sentence"});','Array.from(f.segment("One sentence. Two!"))'),
 'duration':('const f=new Intl.DurationFormat("en",{style:"long"});','f.format({hours:1,minutes:2,seconds:3,milliseconds:4})'),
 'digital':('const f=new Intl.DurationFormat("en",{style:"digital"});','f.format({hours:1,minutes:2,seconds:3,milliseconds:4})'),
}
results={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-parts-instructions-') as tmp:
 for part in a.parts.split(','):
  setup,operation=probes[part];samples={}
  for n in (-1,0,1,999,1000,10000):
   path=pathlib.Path(tmp)/f'{part}-{n}.js';path.write_text((setup if n>=0 else '')+(f'\nlet result;for(let i=0;i<{n};i++)result={operation};print(typeof result);\n' if n>=0 else 'let result;print(typeof result);'))
   subprocess.run([a.offscript,'run',str(path)],check=True,stdout=subprocess.DEVNULL,timeout=180)
   samples[n]=[]
   for repeat in range(a.repeats):
    r=subprocess.run(['taskset','-c','2','perf','stat','-x,','-e','instructions:u','--',a.offscript,'run',str(path)],capture_output=True,text=True,check=True,timeout=180)
    m=re.search(r'(?m)^(\d+),,instructions:u,',r.stderr)
    if not m:raise RuntimeError(r.stderr)
    samples[n].append(int(m[1]))
  median=lambda n:statistics.median(samples[n])
  results[part]={'samples':samples,'construction':median(0)-median(-1),'first_touch':median(1)-median(-1),'first':median(1)-median(0),'thousandth':median(1000)-median(999),'steady_per_call':(median(10000)-median(1000))/9000}
  print(part,results[part]['first'],results[part]['thousandth'],results[part]['steady_per_call'],flush=True)
pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n')
