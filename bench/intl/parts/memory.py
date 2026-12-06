#!/usr/bin/env python3
"""Isolated first-use RssAnon, exact child PID recorded from Popen. No signals."""
import argparse,json,pathlib,runpy,subprocess,tempfile,time
p=argparse.ArgumentParser();p.add_argument('offscript');p.add_argument('--out',required=True);a=p.parse_args()
root=pathlib.Path(__file__).resolve().parents[3]
probes={
 'locale':'const f=new Intl.Locale("en-US");const result=f.getWeekInfo();',
 'values':'const result=Intl.supportedValuesOf("currency");',
 'localeAllInfo':'const f=new Intl.Locale("en-US");const result=[f.getCalendars(),f.getCollations(),f.getHourCycles(),f.getNumberingSystems(),f.getTextInfo(),f.getTimeZones(),f.getWeekInfo()];',
 'valuesAll':'const result=["calendar","collation","currency","numberingSystem","timeZone","unit"].map(k=>Intl.supportedValuesOf(k));',
 'displayNames':'const f=new Intl.DisplayNames("en",{type:"language"});const result=f.of("fr-CA");',
 'grapheme':'const f=new Intl.Segmenter("en",{granularity:"grapheme"});const result=Array.from(f.segment("Café 👨‍👩‍👧‍👦!"));',
 'word':'const f=new Intl.Segmenter("en",{granularity:"word"});const result=Array.from(f.segment("Hello, world! 123."));',
 'sentence':'const f=new Intl.Segmenter("en",{granularity:"sentence"});const result=Array.from(f.segment("One sentence. Two!"));',
 'duration':'const f=new Intl.DurationFormat("en",{style:"long"});const result=f.format({hours:1,minutes:2,seconds:3,milliseconds:4});',
 'digital':'const f=new Intl.DurationFormat("en",{style:"digital"});const result=f.format({hours:1,minutes:2,seconds:3,milliseconds:4});',
}
results={}
with tempfile.TemporaryDirectory(dir=root/'target',prefix='intl-parts-memory-') as tmp:
 for part,probe in probes.items():
  script=pathlib.Path(tmp)/(part+'.js');script.write_text('async function main(){print("before");await new Promise(r=>setTimeout(r,300));'+probe+'print("after");await new Promise(r=>setTimeout(r,300));print(JSON.stringify(result));print(typeof f==="object"?Object.prototype.toString.call(f):"catalogue");}main();')
  subprocess.run([a.offscript,'run',str(script)],check=True,stdout=subprocess.DEVNULL,timeout=180)
  samples=[]
  for repeat in range(5):
   proc=subprocess.Popen([a.offscript,'run',str(script)],text=True,stdout=subprocess.PIPE);sample={'pid':proc.pid}
   for line in proc.stdout:
    label=line.strip()
    if label not in ('before','after'):continue
    time.sleep(.1)
    status=pathlib.Path(f'/proc/{proc.pid}/status').read_text();sample[label]=next(int(x.split()[1])*1024 for x in status.splitlines() if x.startswith('RssAnon:'))
   if proc.wait(timeout=180):raise RuntimeError('Offscript failed')
   sample['delta']=sample['after']-sample['before'];samples.append(sample)
  results[part]=samples;print(part,[s['delta'] for s in samples],flush=True)
pathlib.Path(a.out).write_text(json.dumps(results,indent=2)+'\n')
