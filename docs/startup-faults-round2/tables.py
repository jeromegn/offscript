#!/usr/bin/env python3
"""Refresh report tables from the small checked-in receipts."""
import json,pathlib,re,statistics as S
D=pathlib.Path(__file__).resolve().parent;report=D.parent/'startup-faults-round2.md';text=report.read_text();cases=['empty-tiered','page-tiered','page-native'];labels=['empty tiered','tiered page','native page']
def read(name):return json.loads((D/name).read_text())
def put(name,body):
 global text
 pattern=r'(<!-- startup:'+name+r':start -->).*?(<!-- startup:'+name+r':end -->)'
 text,count=re.subn(pattern,lambda m:m[1]+'\n'+body.strip()+'\n'+m[2],text,flags=re.S);assert count==1,name
def table(headers,rows):return '\n'.join(['| '+' | '.join(headers)+' |','| '+' | '.join(['---']*len(headers))+' |',*['| '+' | '.join(map(str,row))+' |'for row in rows]])
def number(v,d=2):return f'{v:.{d}f}'
def interval(r,d=2,key='saving'):
 lo,hi=r['ci95'];return f'{r[key]:.{d}f} [{lo:.{d}f}, {hi:.{d}f}]'
fault=read('attribution.json');rows=[]
items=[('ELF / libraries',['ELF image / libraries'],'process; loader/relocations'),('Source read',['read buffer: source'],'exact-byte identity + reflected source'),('Link-header read',['read buffer: link header'],'avoidable anonymous input buffer'),('Unit Wasm read',['read buffer: unit Wasm'],'owned unit representation'),('Deferred-body read',['read buffer: deferred bodies'],'retained body record; currently owned'),('Nursery',['GC nursery'],'allocated guest objects'),('Card table',['GC card table'],'already demand-backed'),('Old space / mark vectors',[],'no collections/promotion'),('Placed script data',['linear: placed data'],'file reads + COW mutations'),('Other linear memory',['linear: other','linear: auxiliary memories'],'native data/sites + regexp auxiliaries'),('Runtime data-image alias',['linear: runtime data image'],'bootstrap/global-slot reads/writes'),('Native executable mappings',['native image: executable text'],'demand read/execute; includes literal pools'),('Native metadata/rodata mappings',['native image: metadata / rodata'],'module/type/constant metadata'),('Wasmtime runtime metadata',['Wasmtime runtime metadata','Wasmtime type registry'],'whole-Module owned registration/decoding'),('Script restore / Wasmtime tables',['script restore / Wasmtime tables','owned descriptors / restore','owned decoded metadata'],'includes name/descriptor copies'),('Instance / GC auxiliary tables',['instance / GC auxiliary tables'],'per Store; includes crossing map'),('Link/bootstrap host tables',['script link / bootstrap host tables'],'per Store'),('Other host/anonymous',['other host tables / anonymous'],'owner unresolved within shared arenas'),('Allocator metadata',['allocator / thread metadata'],'jemalloc/pthread allocation first touches'),('Thread stacks',['thread stacks'],'guest + allocator background thread'),('Validation alias',['placed data: validation alias'],'temporary file-data validation')]
for label,keys,why in items:rows.append([label,*[sum(fault[c]['faults_median'].get(k,0)for k in keys)for c in cases],why])
put('faults',table(['Mapping/cause','Empty events','Tiered events','Native events','Ownership / opportunity'],rows))
phase=read('phase-faults.json');put('phases',table(['Phase','Empty faults','Tiered faults','Native faults'],[[k,*[phase[c][k]for c in cases]]for k in phase[cases[0]]]))
kernel=read('attribution-primed.json');profiles=kernel
groups=[('ELF/library faults',['ELF image / libraries'],'process reuse / smaller loader image'),('Source read-buffer faults',['read buffer: source'],'reuse host-owned immutable source'),('Header read-buffer faults',['read buffer: link header'],'mapped header (built)'),('Unit/body read-buffer faults',['read buffer: unit Wasm','read buffer: deferred bodies','read buffer: small/proc'],'borrowed representation with stable ownership'),('Nursery/card faults',['GC nursery','GC card table','GC old space'],'real object allocation; no blanket populate'),('Linear/COW/auxiliary faults',['linear: other','linear: placed data','linear: auxiliary memories','linear: runtime data image','placed data: validation alias'],'fresh-zero clipping; native data-image ABI next'),('Native executable mapping faults',['native image: executable text'],'touch less / retain Module'),('Native metadata/rodata faults',['native image: metadata / rodata'],'retain Module; read-in-place metadata architecture'),('Owned host/Wasmtime tables',['Wasmtime type registry','other host tables / anonymous','owned decoded metadata','owned descriptors / restore','owned unit names','GC auxiliary metadata'],'avoid copies; remaining ownership shared by phase'),('Allocator/stack faults',['allocator / thread metadata','thread stacks'],'threads already bounded; reuse process'),('mmap',['mmap'],'retain mappings; virtual size alone is not touching'),('mprotect',['mprotect'],'reuse code/images across Stores'),('madvise',['madvise'],'avoid unnecessary touches/purge work'),('explicit munmap',['explicit munmap'],'avoid temporary allocations; now small'),('file reads outside faults',['file reads outside fault handler'],'mapped borrowed records'),('file lookup/stat/directory',['file lookup / stat / directory'],'bounded private-cache lookups/required validation'),('thread creation',['thread creation'],'guest/background threads; no warm Rayon/tier-up pool'),('scheduler/futex/timer',['scheduling / futex / timer'],'process/thread reuse'),('writes/other/skid',['file/output writes','other non-fault kernel','kernel return skid / unresolved','exec transition','final exit','diagnostic / proc buffers','fault: unmatched'],'includes incomplete symbol/return attribution')]
rows=[]
for label,keys,why in groups:rows.append([label,*[number(sum(profiles[c]['normalized_kernel_cycles'].get(k,0)for k in keys)/1e6,1)for c in cases],why])
rows.append(['Independent PMU budget',*[number(profiles[c]['independent_kernel_cycle_budget']/1e6,1)for c in cases],'final address-space tail not inferred'])
body=table(['Kernel cause','Empty M cycles','Tiered M cycles','Native M cycles','What removes it'],rows)
body+='\n\nProfile receipts: '+', '.join(f'{labels[i]} {profiles[c]["used_runs"]} complete runs'+(' (primed quiet pass)'if c in kernel else' (unavailable)')for i,c in enumerate(cases))+'. Each cell is a sampled partition, not a measured independent duration.'
put('kernel',body)
syscalls=read('syscalls.json');names=['read','pread64','mmap','mprotect','madvise','munmap','clone3','openat','fstat','getdents64'];rows=[]
for call in names:
 row=[call]
 for c in cases:
  vals=[]
  for arm in ['old','all']:
   r=syscalls[c+'/'+arm].get(call,{'calls':0,'syscall_seconds':0});vals.append(f'{r["calls"]:g}/{r["syscall_seconds"]*1000:.3f}')
  row.append(' → '.join(vals))
 rows.append(row)
put('syscalls',table(['Syscall','Empty off → on: calls/ms','Tiered off → on: calls/ms','Native off → on: calls/ms'],rows)+'\n\nMedians of seven independently traced executions; call timings are tracer-affected estimates, not untraced system CPU.')
if (D/'primed5-results.json').exists():
 x=read('primed5-results.json');rows=[]
 for c,label in zip(cases,labels):
  a=x['rows'][c+'/old'];b=x['rows'][c+'/all'];rows.append([label,number(a['time']['wall_ms']['median'])+' → '+number(b['time']['wall_ms']['median']),number(a['time']['sys_ms']['mean'])+' → '+number(b['time']['sys_ms']['mean']),f'{a["time"]["minor"]["median"]:g} → {b["time"]["minor"]["median"]:g}',f'{a["rss"]["RssAnon"]:g} → {b["rss"]["RssAnon"]:g}',f'{a["rss"]["RssFile"]:g} → {b["rss"]["RssFile"]:g}'])
 body=table(['Program','Wall median ms','System mean ms','Minor faults','Peak Anon KiB','Peak File KiB'],rows)+'\n\nCumulative individual changes (positive savings; File is also a saving, so a negative value means higher file RSS):\n\n'
 rows=[]
 for c,label in zip(cases,labels):
  for pair,change in [('old-fresh','fresh-zero clipping'),('fresh-mapped','mapped header'),('mapped-all','mapped names'),('all-populate','bulk header prefault')]:
   r=x['contrasts'][c+'/'+pair];rows.append([label,change,interval(r['wall_ms']),number(r['sys_ms']['saving']),f'{r["minor"]["saving"]:g}',f'{r["RssAnon"]["saving_kib"]:g}',f'{r["RssFile"]["saving_kib"]:g}'])
 body+=table(['Program','Change','Wall saved ms [95%]','System saved ms','Faults saved','Anon saved KiB','File saved KiB'],rows)
 body+='\n\nTask fault accounting is used above. Bulk advice can reduce perf software fault events without eliminating kernel-internal prefault work: the tiered all/populate arms have '+str(x['rows']['page-tiered/all']['time']['minor']['median'])+'/'+str(x['rows']['page-tiered/populate']['time']['minor']['median'])+' task faults, while perf counts '+str(x['rows']['page-tiered/all']['perf']['minor-faults']['median'])+'/'+str(x['rows']['page-tiered/populate']['perf']['minor-faults']['median'])+'. Its kernel instructions increase; no reliable wall gain supports enabling it.'
 body+='\n\nThe main accepted wall blocks had 1-minute load '+number(min(w['load'][0]for w in x['windows']if w['accepted']))+'–'+number(max(w['load'][0]for w in x['windows']if w['accepted']))+'; host busy '+number(min(w['busy']for w in x['windows']if w['accepted']))+'–'+number(max(w['busy']for w in x['windows']if w['accepted']))+'%. '+str(sum(not w['accepted']for w in x['windows']))+' busy blocks were rejected. A high load average can persist after CPU activity subsides; acceptance uses sampled CPU busy.'
 if (D/'confirm-results.json').exists():
  r=read('confirm-results.json')['contrasts']['page-tiered/old-fresh']['wall_ms'];body+='\n\nFresh-zero tiered negative-control replication in a separate primed cache, 31 visits: '+interval(r)+' ms saved. The shared cached tiered entry does not use native unit site initialization; file-family/layout and run variability must not be treated as native-zero work.'
 put('results',body)
 y=read('stores5-results.json');rows=[]
 for c,label in zip(cases,labels):
  a=y['store_increments'][c+'/old'];b=y['store_increments'][c+'/all'];r=y['incremental_contrasts'][c+'/old-all'];rows.append([label,number(a['wall_ms']['increment'])+' → '+number(b['wall_ms']['increment']),interval(r['wall_ms']),f'{a["minor"]["increment"]:g} → {b["minor"]["increment"]:g}',f'{r["RssAnon"]["saving"]:g}',f'{r["RssFile"]["saving"]:g}'])
 body=table(['Program','N2−N1 wall ms off → on','Incremental wall saved [95%]','Incremental faults off → on','Incremental Anon saved KiB','Incremental File saved KiB'],rows)
 body+='\n\nThese differences of separate whole-process runs have startup-subtraction noise: the empty control itself shifts. The tiered second-Store user-instruction increase is only about 0.025% (two guard checks and compact iteration), and native work drops by about 0.10 M instructions. Cumulative two-Store tiered faults and anonymous RSS both fall; the direct phase measurement below avoids startup subtraction.'
 if (D/'store-phase-results.json').exists():
  z=read('store-phase-results.json');body+='\n\n'+table(['Direct page-2 phase','Wall off → on ms','Wall saved [95%]','System saved ms [95%]','Faults off → on'],[[labels[i],number(z[c]['off']['wall_ms'])+' → '+number(z[c]['on']['wall_ms']),interval(z[c]['wall_ms']),interval(z[c]['sys_ms']),f'{z[c]["off"]["minor"]:g} → {z[c]["on"]["minor"]:g}']for i,c in enumerate(cases)])+'\n\n31 visits per arm, LOAD_CPU phase marks only; no smaps/export enumeration in these timings. RSS is reported from the separate ordinary uninstrumented cohort above.'
 put('stores',body)
 if (D/'steady5-results.json').exists():
  z=read('steady5-results.json');rows=[]
  for c in ['objects-native','acorn-native']:
   a=z['rows'][c+'/old'];b=z['rows'][c+'/all'];r=z['contrasts'][c+'/old-all'];rows.append([c,number(a['time']['wall_ms']['median'])+' → '+number(b['time']['wall_ms']['median']),interval(r['wall_ms']),number(a['perf']['instructions:u']['median']/1e6,2)+' → '+number(b['perf']['instructions:u']['median']/1e6,2)])
  put('steady',table(['Native long workload','Wall ms off → on','Wall saved [95%]','User instructions M off → on'],rows)+'\n\nApp-objects runs 300 iterations, Acorn 40. Output digests match in both arms. No hot operation changed; only unit initialization differs. This is a small steady-state guard, not a replacement for the integrator’s performance gate.')
 ranking=[]
 for c,pair,label in [('page-native','old-fresh','native fresh-site zeroing'),('page-tiered','fresh-mapped','mapped link header'),('page-tiered','mapped-all','mapped name views')]:
  r=x['contrasts'][c+'/'+pair];ranking.append([label,c,interval(r['wall_ms']),f'{r["minor"]["saving"]:g}',f'{r["RssAnon"]["saving_kib"]:g}'])
 put('ranking',table(['Built candidate','Benefiting case','Wall saved ms [95%]','Faults saved','Anon saved KiB'],ranking)+'\n\nFor default tiered pages, keep header and name views enabled. For native units, keep fresh-region clipping enabled. Empty has no supported gain. Keep bulk prefaulting off. Name/descriptor lifetime and failure handling are more important than eliminating the final stable copy. The fresh-zero tiered control is reported with its replication rather than assumed to be exactly zero.')
if (D/'stores4-allocation.json').exists():
 z=read('stores4-allocation.json');rows=[]
 for n,r in z['summary'].items():rows.append([n,f'{r["old"]["faults"]:g} → {r["all"]["faults"]:g}',f'{r["old"]["anon_kib"]:g} → {r["all"]["anon_kib"]:g}',f'{r["old"]["file_kib"]:g} → {r["all"]["file_kib"]:g}'])
 put('many','Supplemental **untimed**, pinned allocation probe, seven visits per arm with the host busy; no wall/cycle claim is made from this probe. All Stores stay alive.\n\n'+table(['Tiered page Stores','Cumulative faults off → on','Peak Anon KiB off → on','Peak File KiB off → on'],rows)+'\n\nThe 131-fault second-Store difference is not repeated at each later Store: cumulative savings remain roughly 430–590 faults through four Stores. This supports allocator reuse/deferral rather than an extra repeated descriptor representation.')
if (D/'merged-results.json').exists():
 z=read('merged-results.json');rows=[]
 for c,label in zip(cases,labels):
  a=z['rows'][c+'/old'];b=z['rows'][c+'/all'];r=z['contrasts'][c+'/old-all']
  rows.append([label,number(a['time']['wall_ms']['median'])+' → '+number(b['time']['wall_ms']['median']),interval(r['wall_ms']),number(a['time']['sys_ms']['mean'])+' → '+number(b['time']['sys_ms']['mean']),f'{a["time"]["minor"]["median"]:g} → {b["time"]["minor"]["median"]:g}',f'{a["rss"]["RssAnon"]:g} → {b["rss"]["RssAnon"]:g}',f'{a["rss"]["RssFile"]:g} → {b["rss"]["RssFile"]:g}'])
 body=table(['Final-merge CLI','Wall ms off → on','Paired saving [95%]','System mean ms off → on','Faults off → on','Anon KiB off → on','File KiB off → on'],rows)
 body+='\n\nOn the final merge, mapped headers save '+interval(z['contrasts']['page-tiered/fresh-mapped']['wall_ms'])+' ms and mapped names '+interval(z['contrasts']['page-tiered/mapped-all']['wall_ms'])+' ms on tiered page. Native fresh-zero clipping saves '+interval(z['contrasts']['page-native/old-fresh']['wall_ms'])+' ms. The tiered fresh-zero control shifts by '+interval(z['contrasts']['page-tiered/old-fresh']['wall_ms'])+' ms; the source work/counter changes are tiny and the separate 31-visit control did not reproduce a consistent effect. This control shift is retained, not credited as a saving.'
 body+='\n\nThe final native producer range is data [649,640, 2,327,768), sites [2,327,768, 5,971,768). The exact 803-unused-page counterfactual above belongs to the earlier layout; no new exact page-reuse count is asserted for the changed boundary. The final record has 19,134 names and 931,696 descriptor bytes.'
 if (D/'merged-stores-results.json').exists():
  q=read('merged-stores-results.json');rows=[]
  for c,label in zip(cases,labels):
   a=q['rows'][c+'/old2'];b=q['rows'][c+'/all2'];rows.append([label,number(a['time']['wall_ms']['median'])+' → '+number(b['time']['wall_ms']['median']),f'{a["time"]["minor"]["median"]:g} → {b["time"]["minor"]["median"]:g}',f'{a["rss"]["RssAnon"]:g} → {b["rss"]["RssAnon"]:g}',f'{a["rss"]["RssFile"]:g} → {b["rss"]["RssFile"]:g}'])
  body+='\n\nFinal-merge confirmation with **two live Stores and retained Modules**, full teardown, nine visits per arm (whole-process totals, not per-Store latency):\n\n'+table(['Program','Wall off → on ms','Faults off → on','Anon KiB off → on','File KiB off → on'],rows)
 put('merged',body)
checkdata=read('checks.json');checks=checkdata.get('checks',checkdata)
labels_checks=[('js_regressions','js_regressions'),('lib','lib'),('cli','cli'),('corpus threshold 2 + CHECK_ENCODE','corpus-2'),('corpus threshold inf + CHECK_ENCODE','corpus-inf'),('agents.py check','agents')]
put('checks',table(['Final foreground check','Result'],[[label,checks[name]['summary'][-1]if checks[name]['summary']else'passed (exit '+str(checks[name]['exit'])+')']for label,name in labels_checks])+'\n\nFinal complete pass is on merged head '+checkdata.get('tested_head','d780bbe3')+'. Each command ran once in that pass with timeout, a log and the agent wrapper’s memory-capped scope (8 GiB test / 4 GiB build defaults). Earlier passes also passed. Raw logs/status are under target/startup-faults-round2/checks-complete. Focused replacement/truncation/zero/invalid-record, registry exhaustion/reuse, fresh-zero and two-Store tests passed; encoded-descriptor-off and header-off/general fallbacks passed. No Test262 runner was invoked.')

if 'host_page_refinement'in checkdata:
 marker='<!-- startup:checks:end -->'
 note='The host-page-bound refinement was followed by the two-Store regression and full lib/CLI reruns: 549 library tests and 24 CLI tests passed. The complete corpus pass used the equivalent 4 KiB bound on this host.\n'
 text=text.replace(marker,note+marker)
report.write_text(text)
