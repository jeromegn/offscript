#!/usr/bin/env python3
"""Summarize paired native CompressionStream runs without hiding raw samples."""
import argparse,csv,json,pathlib,statistics,math,collections
p=argparse.ArgumentParser()
p.add_argument('--perf',default='target/web-compress/perf-final-code/results.json')
p.add_argument('--small',default='target/web-compress/perf-1k-final-code/results.json')
p.add_argument('--memory',default='target/web-compress/memory-final-code/results.json')
p.add_argument('--out',default='docs/web-compress')
a=p.parse_args();out=pathlib.Path(a.out);out.mkdir(parents=True,exist_ok=True)
large=json.loads(pathlib.Path(a.perf).read_text());small=json.loads(pathlib.Path(a.small).read_text());memory=json.loads(pathlib.Path(a.memory).read_text())
assert len(large)>=384 and len(small)>=96 and len(memory)==288
for name,rows in [('performance',large),('chunks-1k',small),('resident-memory',memory)]:
 (out/(name+'.json')).write_text('[\n'+',\n'.join(json.dumps(row,separators=(',',':')) for row in rows)+'\n]\n')
formats=['deflate','deflate-raw','gzip','brotli'];kinds=['text','random'];engines=['offscript','node']
def select(rows,**keys):return [r for r in rows if all(r[k]==v for k,v in keys.items())]
def med(rows,key):return statistics.median(r[key] for r in rows)
def best(rows,key):return max(r[key] for r in rows)
def number(x):return f'{x:,.1f}' if abs(x)<10000 else f'{x:,.0f}'
cpus=sorted({str(row.get('cpu','16')) for row in large+small+memory});assert len(cpus)==1
lines=['# Compression measurements','',
 f'At least three paired repetitions on CPU {cpus[0]}; noisy cases receive additional repetitions. Throughput is the best warm run; instruction counts are medians of N minus zero controls. Each run processes 64 MiB total, as 64 serial 1-MiB streams or one 64-MiB stream. All non-chunk-overhead tests use 64-KiB input chunks. Both engines decode the same Node-produced compressed fixture. MiB/s always counts plaintext bytes, including for decompression and reverse piping. Instructions/input byte counts bytes actually supplied to the first transform, hence compressed bytes for decompression and reverse piping.','',
 'Offscript is the required wrapper test262 profile (Rust opt-level 2, debug assertions on); Node is 24.16.0. Offscript AOT compilation and common data preparation are excluded by the paired controls. Normal Node in-process JIT and GC activity remains part of its runtime. Text is a repeating ASCII paragraph; random is seeded xorshift with an 8-MiB period, longer than either encoder window. Brotli uses quality 5/window 20 in Offscript versus the Node default quality 11/window 22; these are API defaults, not equal-quality encoder comparisons. Deflate uses the library default level 6.','']
summary=[]
for op,title in [('compress','Compression'),('decompress','Decompression'),('roundtrip','pipeThrough: compress → decompress'),('reverse','pipeThrough: decompress → compress')]:
 lines+=['## '+title,'','| Format | Data | MiB | Offscript MiB/s | Node MiB/s | Offscript instructions/input B | Node instructions/input B |','| --- | --- | ---: | ---: | ---: | ---: | ---: |']
 for fmt in formats:
  for kind in kinds:
   for size in [1048576,67108864]:
    row=dict(operation=op,format=fmt,kind=kind,size=size)
    values=[]
    for engine in engines:
     rs=select(large,operation=op,format=fmt,kind=kind,size=size,engine=engine)
     assert len(rs)>=3
     row[engine+'_mib_per_second']=best(rs,'mib_per_second');row[engine+'_instructions_per_input_byte']=med(rs,'instructions_per_input_byte')
    lines.append(f'| {fmt} | {kind} | {size//1048576} | '+ ' | '.join(number(row[k]) for k in ['offscript_mib_per_second','node_mib_per_second','offscript_instructions_per_input_byte','node_instructions_per_input_byte'])+' |')
    summary.append(row)
 lines+=['']
lines+=['## Compression output size','', 'Output bytes per stream at the engine API defaults. Codec quality and block choices are implementation-defined.','', '| Format | Data | MiB | Offscript output B | Node output B |','| --- | --- | ---: | ---: | ---: |']
for fmt in formats:
 for kind in kinds:
  for size in [1048576,67108864]:
   values=[]
   for engine in engines:
    r=select(large,operation='compress',format=fmt,kind=kind,size=size,engine=engine)[0]
    values.append(r['samples']['1']['bytes']//r['iterations'])
   lines.append(f'| {fmt} | {kind} | {size//1048576} | {values[0]:,} | {values[1]:,} |')
lines+=['','## 1-KiB chunk overhead','',
 '1-MiB payloads, 64 streams per run. Incremental instructions per additional input chunk = (median instructions at 1 KiB − median instructions at 64 KiB) / additional chunk count. This includes source-view creation, promise/stream dispatch, host crossings, metadata/copies and codec chunking effects; it is not an isolated host-call latency. A dash means both chunk sizes submit exactly one compressed input chunk. Unresolved means the total-instruction sample ranges overlap; the parenthesized median difference is too noisy to isolate an overhead.','',
 '| Format | Data | Operation | Offscript instructions/additional chunk | Node instructions/additional chunk |','| --- | --- | --- | ---: | ---: |']
for fmt in formats:
 for kind in kinds:
  for op in ['compress','decompress']:
   values=[]
   for engine in engines:
    old=select(large,operation=op,format=fmt,kind=kind,size=1048576,engine=engine)
    new=select(small,operation=op,format=fmt,kind=kind,size=1048576,engine=engine)
    assert len(old)>=3 and len(new)>=3
    additional=math.ceil(new[0]['input_bytes']/1024)-math.ceil(old[0]['input_bytes']/65536)
    def instructions(rs):return statistics.median((r['samples']['1']['instructions']-r['samples']['0']['instructions'])/r['iterations'] for r in rs)
    if not additional:values.append('—')
    else:
     point=number((instructions(new)-instructions(old))/additional)
     raw=lambda rs:[(r['samples']['1']['instructions']-r['samples']['0']['instructions'])/r['iterations'] for r in rs]
     before,after=raw(old),raw(new)
     overlap=max(min(before),min(after))<=min(max(before),max(after))
     values.append('unresolved ('+point+')' if overlap else point)
   lines.append(f'| {fmt} | {kind} | {op} | {values[0]} | {values[1]} |')
lines+=['','## Resident memory','',
 'Whole-process peak RSS (VmRSS), median of three approximately 1-ms sampled peaks, in MiB. Each cell is Offscript / Node. Includes live data, retained allocator/GC capacity, input fixtures and process overhead; it must not be described as codec allocation alone. One and eight 1-MiB streams are kept active at a controlled pause; 64-MiB payloads use one stream. Output is drained and the final compressed byte withheld to keep decoders active during the pause, then supplied before closing. All streams are finished concurrently; reported peaks include close/trailer work, while raw steady fields cover only the pause. Startup compilation is warmed and excluded. File-backed pages are included; the raw records separately retain RssAnon. Sampling can miss short peaks. See the main document native allocation census for separate format-bounded host workspaces.','',
 '| Format | Data | Operation | 1 MiB, one stream | 1 MiB, eight streams | 64 MiB, one stream |','| --- | --- | --- | ---: | ---: | ---: |']
for fmt in formats:
 for kind in kinds:
  for op in ['compress','decompress']:
   cells=[]
   for size,n in [(1048576,1),(1048576,8),(67108864,1)]:
    vals=[]
    for engine in engines:
     rs=select(memory,format=fmt,kind=kind,operation=op,size=size,streams=n,engine=engine);assert len(rs)>=3
     vals.append(f"{med(rs,'peak_rss_kib_sampled')/1024:.1f}")
    cells.append(' / '.join(vals))
   lines.append(f'| {fmt} | {kind} | {op} | '+' | '.join(cells)+' |')
noise=[]
for label,rows in [('64-KiB',large),('1-KiB',small)]:
 groups=collections.defaultdict(list)
 for row in rows:groups[(row['format'],row['kind'],row['size'],row['operation'],row['engine'])].append(row)
 for key,rs in groups.items():
  times=[r['mib_per_second'] for r in rs];ins=[r['instructions_per_input_byte'] for r in rs]
  noise.append(dict(chunk=label,case=list(key),samples=len(rs),throughput_cv=statistics.stdev(times)/statistics.mean(times),instruction_cv=statistics.stdev(ins)/statistics.mean(ins),throughput_min=min(times),throughput_max=max(times),instruction_min=min(ins),instruction_max=max(ins)))
(out/'variation.json').write_text(json.dumps(noise,indent=2)+'\n')
lines+=['','## Sampling variation','', 'Workloads run serially on a core outside the agent build/test CPU set. A first CPU-16 matrix encountered substantial build/test contention and was discarded; the complete matrix was rerun on CPU '+cpus[0]+'. Background host/UI activity remains, so elapsed throughput is approximate. Cases with more than 25% throughput range or 5% instruction range receive additional runs; raw samples remain available. Coefficients of variation below are computed per workload and then summarized across workloads.','', '| Dataset / engine | Median instruction CV | Maximum instruction CV | Median throughput CV | Maximum throughput CV |','| --- | ---: | ---: | ---: | ---: |']
for label in ['64-KiB','1-KiB']:
 for engine in engines:
  rs=[r for r in noise if r['chunk']==label and r['case'][-1]==engine]
  lines.append(f'| {label} / {engine} | '+ ' | '.join(f'{v*100:.2f}%' for v in [med(rs,'instruction_cv'),best(rs,'instruction_cv'),med(rs,'throughput_cv'),best(rs,'throughput_cv')])+' |')
lines+=['', 'Variation records: [all workloads](variation.json).', '']
lines+=['', 'Raw paired counters, elapsed times, load and sampled memory: [64-KiB workloads](performance.json), [1-KiB workloads](chunks-1k.json), [resident state](resident-memory.json).', '']
(out/'measurements.md').write_text('\n'.join(lines))
with (out/'performance.csv').open('w') as f:
 writer=csv.DictWriter(f,fieldnames=list(summary[0]),lineterminator='\n');writer.writeheader();writer.writerows(summary)
print(json.dumps(summary,indent=2))
