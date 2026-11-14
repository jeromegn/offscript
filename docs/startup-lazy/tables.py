#!/usr/bin/env python3
"""Fill report tables from small reductions, without manually transcribing rows."""
import json,pathlib,statistics
from measure import ROOT
D=ROOT/'docs/startup-lazy';T=ROOT/'target/startup-lazy';report=ROOT/'docs/startup-lazy.md'
def load(p):return json.load(open(p))
def table(headers,rows):return '\n'.join(['| '+' | '.join(headers)+' |','|'+'|'.join(['---']*len(headers))+'|',*['| '+' | '.join(map(str,r))+' |' for r in rows]])
def fmt(v,n=3):return f'{v:.{n}f}'
def M(v):return fmt(v/1e6,2)
replacements={}
b=load(D/'baseline-summary.json')['rows'];keys=list(b)
replacements['BASELINE_TABLE']=table(['Program / mode','wall','user','system','ins:u M','cycles:u M','minor','major','Anon KiB','File KiB'],[[k,*[fmt(r['time.'+f]['median' if f=='wall_ms' else 'mean']) for f in ['wall_ms','user_ms','sys_ms']],M(r['perf.instructions:u']['median']),M(r['perf.cycles:u']['median']),int(r['time.minor']['median']),int(r['time.major']['median']),int(r['rss.peak.RssAnon']['median']),int(r['rss.peak.RssFile']['median'])] for k,r in b.items()])
u=load(D/'kernel-usage-summary.json');replacements['KERNEL_USAGE_TABLE']=table(['Program / mode','before main','inside main','after main','total','minor faults before / inside / after'],[[k,*[fmt(r['sys_ms'][f+'_mean']) for f in ['start','mid','tail','total']], ' / '.join(fmt(r['minor'][f+'_mean'],1) for f in ['start','mid','tail'])] for k,r in u.items()])
s=load(D/'syscalls.json');replacements['SYSCALL_TABLE']=table(['Program / mode','mmap','mprotect','munmap','madvise','read','clone3','futex'],[[k,*[str(int(s[k].get(f,{}).get('count_median',0))) for f in ['mmap','mprotect','munmap','madvise','read','clone3','futex']]] for k in keys])
c=load(D/'cold.json')['rows'];replacements['COLD_TABLE']=table(['Program / mode','evicted MiB','warm wall ms','cold wall ms','warm / cold major faults','warm / cold minor faults'],[[k,fmt(r['file_bytes']/1048576,1),fmt(r['warm']['wall_ms']),fmt(r['cold']['wall_ms']),str(int(r['warm']['major']))+' / '+str(int(r['cold']['major'])),str(int(r['warm']['minor']))+' / '+str(int(r['cold']['minor']))] for k,r in c.items()])
p=load(D/'phases.json');rows=[]
for k in keys:
 r=p[k]['phases'];v=lambda n:r.get(n,{}).get('instructions',0);boot=v('bootstrap');link=v('script link');guest=v('execution inclusive')-boot-link
 disjoint=sum(v(n) for n in ['engine setup full','source identity cache record program native','runtime native','instantiate','execution inclusive','store release','module metadata and type release']);other=b[k]['perf.instructions:u']['median']-disjoint
 rows.append([k,*[M(v(n)) for n in ['engine setup full','source identity cache record program native','runtime native','instantiate']],M(boot) if boot else '—',M(link) if link else '—',M(v('execution inclusive')),M(guest) if boot else 'incl. bootstrap',M(v('store release')+v('module metadata and type release')),M(other)])
replacements['PHASE_TABLE']=table(['Program / mode','engine','identity/cache','runtime','instantiate','bootstrap*','link*','exec inclusive','guest','release','other≈'],rows)
s=load(D/'slopes.json');r=s['size-base']['diagnostic_subphases'];replacements['METADATA_TABLE']=table(['Runtime-only subphase','release M instructions'],[[k,M(r[k]['instructions'])] for k in ['metadata decode','mapped locations and names','register module types','trace and trampoline maps','canonicalize runtime usage','unregister type collection','module metadata and type release']])+'\n\nUnregister is nested inside module release; do not add it twice.'
rows=[]
for label,r in s.items():
 if label=='skip-web-early':continue
 e=r['programs']['empty-tiered'];p=r['programs'].get('page-tiered');rows.append([label,M(e['perf.instructions:u']),M(p['perf.instructions:u']) if p else '—',int(e.get('time.minor',0)),int(p.get('time.minor',0)) if p else '—',r['image_bytes'],r['sections']['.text'],r['runtime']['bytes']])
replacements['SIZE_TABLE']=table(['Padding variant','empty M ins','page M ins','empty minor','page minor','image B','native text B','metadata B'],rows)
rows=[]
for variant,control,n,unit in [('fn1024','size-base',1024,'exported function'),('private-fn1024','v7-base',1024,'private function'),('global1024','size-base',1024,'exported i32 global'),('private-global1024','v7-base',1024,'private i32 global'),('type512','type-base',512,'canonical GC type'),('text4096','text0',48,'KiB unused text')]:
 r=s[variant];c=s[control];vals=[]
 for k in ['empty-tiered','page-tiered','empty-native','page-native']:
  vals.append(fmt((r['programs'][k]['perf.instructions:u']-c['programs'][k]['perf.instructions:u'])/n,1) if k in r['programs'] and k in c['programs'] else '—')
 rows.append([unit,*vals,fmt((r['image_bytes']-c['image_bytes'])/n,1),fmt((r['sections']['.text']-c['sections']['.text'])/n,1)])
replacements['SLOPE_TABLE']=table(['per added…','empty tiered ins','page tiered ins','empty native ins','page native ins','image B','text B'],rows)
a=load(D/'experiments-tiered.json')['rows']|load(D/'experiments-native.json')['rows'];identity=load(D/'entry-identity.json')['rows'];f=load(D/'focus-summary.json')['rows']
rows=[]
for k in keys:
 vals=[]
 for variant in ['no-teardown','encoded','no-bg','main-thread','populate-gc4','populate-code']:
  focus=f.get(k+'/'+variant)
  vals.append(fmt(focus['saved_wall_median_ms'] if focus else a[k+'/'+variant]['time.wall_ms']['median']))
 rows.append([k,*vals])
text=table(['Program / mode','no teardown','encoded descriptors','no allocator bg','caller thread','populate GC 4MiB','populate all code'],rows)
text+='\n\nWall ms saved; focused 101-run empty/page tiered values replace broad timing values where available. Other rows are broad 31-run results and may be unresolved. See JSON intervals. Native encoded-descriptor values are negative controls (path unused).\n\n'
rows=[]
for k in keys:
 r=identity[k+'/provided-entry'];w=r['time.wall_ms'];rows.append([k,fmt(w['median']),f"[{fmt(w['ci95'][0])}, {fmt(w['ci95'][1])}]",M(r['perf.instructions:u']['median']),fmt(r['time.user_ms']['mean']),fmt(r['time.sys_ms']['mean'])])
text+=table(['Clean supplied entry identity','wall saved ms','95% interval','user ins saved M','user CPU saved mean ms','system CPU saved mean ms'],rows)
text+='\n\nCPU split means are noisy; e.g. an opposite-signed user/system pair is not proof of moving work across privilege levels. No kernel PMU count was available. Objects-tiered background tier-up makes its instruction deltas less stable.\n\n'
rows=[]
for k in ['empty-tiered','page-tiered']:
 for variant in ['no-teardown','encoded','no-bg','main-thread','populate-gc4']:
  r=a[k+'/'+variant];focus=f[k+'/'+variant];rows.append([k+'/'+variant,M(r['perf.instructions:u']['median']),M(r['perf.cycles:u']['median']),fmt(focus['saved_user_mean_ms']),fmt(focus['saved_sys_mean_ms']),fmt(r['time.minor']['median'],0),fmt(r['rss.peak.RssAnon']['median'],0),fmt(r['rss.peak.RssFile']['median'],0)])
text+=table(['Focused candidate','ins:u saved M','cycles:u saved M','user saved mean ms','system saved mean ms','minor saved','peak Anon saved KiB','peak File saved KiB'],rows)
replacements['EXPERIMENT_TABLES']=text
replacements['RANKING_TABLE']=table(['Rank / policy','tiered page ms saved','empty tiered ms saved','page / empty user ins saved M','Where it applies'],[
 ['1. Retain Module across stores','1.344 (incremental, noisy)','1.165','14.78 / 14.81','Engine/Module reused; not fresh CLI'],
 ['2. Caller supplies existing strong identity','0.904 [0.842, 1.078]','0.073 [−0.032, 0.184]','6.86 / ~0','Caller already owns verified digest'],
 ['3. Exit after required completion','0.501 [0.327, 0.579]','0.347 [0.281, 0.421]','5.51 / 3.59','Process-final CLI only'],
 ['4. Keep descriptors encoded','0.238 [0.130, 0.457]','0.001 [−0.110, 0.081]','6.76 / ~0','New large tiered script/store'],
 ['5. Selective nursery fault batching','0.184 [0.074, 0.394]','−1.140 [−1.206, −1.056]','0.035 / ~0','Only known high-use heap; reject blanket policy']])
x=load(T/'script-slope/summary.json');rows=[]
for n,r in x.items():rows.append([n,r['source_bytes'],M(r['instructions']),* [M(r['phases'][name]['instructions']) for name in ['descriptor decode','script link','script link: names','script link: data and registration']],r['phases']['script link']['minor']])
replacements['SCRIPT_SLOPE_NOTE']='A direct controlled script-size check puts 0/1,024/4,096 never-called functions inside a never-called `outer`, avoiding a global declaration per padded function. It still restores their descriptors. Fifteen whole-process counter and nine phase repetitions, tiered only:\n\n'+table(['uncalled functions','source B','total M ins','descriptor decode M','link M','names M','data+registration M','link minor'],rows)+'\n\nFrom 0 to 4,096, link costs **306 instructions per uncalled function**, of which ~170 are name work and ~136 data/registration; restore descriptor decode adds ~361/function. Total startup slope is ~1,279/function including source identity, records, execution/setup and release. Bind is flat (~572 instructions) here because these functions have no free variables; the page\'s closures have additional work. Bodies remain deferred. This supplies a direct unused-script-function slope rather than dividing page totals by its function count.'
r=load(T/'retain-summary.json')['rows'];rows=[]
for k in keys:
 v=r[k+'/retain-modules']['saving'];rows.append([k,fmt(v['time.wall_ms']['median']),f"[{fmt(v['time.wall_ms']['ci95_median'][0])}, {fmt(v['time.wall_ms']['ci95_median'][1])}]",M(v['perf.instructions:u']['median'])])
replacements['RETAIN_NOTE']='A narrower process-exit experiment retains loaded Modules until OS exit, while still dropping Stores and running normal CLI completion. This is not a disk registry snapshot and does not avoid initial registration. A 51-run quiet pair isolates much of metadata destruction without bypassing Store cleanup:\n\n'+table(['Retain Modules only','wall saved ms','95% interval','user ins saved M'],rows)+'\n\nOn the tiered page it saves **0.392 ms [0.230, 0.507] and 3.42 M instructions**; empty **0.226 ms [0.112, 0.357] and 3.45 M**. Native page saves 0.555 ms / 7.76 M. These are alternatives overlapping the full-exit and reuse experiments, not additional savings. The prototype deliberately leaks retained immutable Modules for final process exit; that is inappropriate per live-process Store drop. It preserves host Store destruction, but would still need a documented process-final ownership policy.'
s=report.read_text()
for key,value in replacements.items():
 marker='<!-- '+key+' -->'
 if marker in s:s=s.replace(marker,value)
 else:print('already filled or missing',key)
report.write_text(s)
print('tables filled; phase profile note remains for final profiles')
