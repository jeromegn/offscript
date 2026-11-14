#!/usr/bin/env python3
"""Join fault addresses, live mappings, read destinations and GC/linear ranges.
Complete software events are counts; hardware cycle partitions remain estimates.
"""
import ast,collections,json,pathlib,re,statistics,sys,time,os
from measure import ROOT,P
os.sched_setaffinity(0,{14});T=ROOT/'target/startup-faults-round2'
offset=time.time()-time.monotonic()
def traces(path):
 fds={};reads=[];writes=[];buffers={};starts={}
 for line in path.read_text().splitlines():
  m=re.match(r'(\d+)\s+([\d.]+)\s+(.*)',line)
  if not m:continue
  tid,t,rest=int(m[1]),float(m[2]),m[3]
  m=re.search(r'openat\(.*= (\d+)<([^>]+)>',rest)
  if m:fds[int(m[1])]=m[2]
  m=re.match(r'write\(2(?:<[^>]*>)?, ("(?:\\.|[^"\\])*")',rest)
  if m:
   text=ast.literal_eval(m[1]);starts.setdefault(tid,t);buffers[tid]=buffers.get(tid,'')+text
   if '\n'in buffers[tid]:
    writes.append((starts.pop(tid),t,buffers.pop(tid)))
  m=re.match(r'(read|pread64)\((0x[\da-f]+), (0x[\da-f]+), (0x[\da-f]+)',rest)
  if m:
   fd,ptr,n=int(m[2],16),int(m[3],16),int(m[4],16)
   reads.append((ptr,ptr+n,fds.get(fd,'unknown'),t))
 return reads,writes
def classify(addr,maps,regions,stack,tail,reads,t):
 text='\n'.join(stack)+'\n'+tail
 for lo,hi,label in regions:
  if lo<=addr<hi:return label
 # The other imported linear memories use multi-GiB PROT_NONE
 # reservations. Perf may report their merged VMA, so inspect every live
 # reservation rather than only the latest small file-data overlay.
 if any(lo<=addr<hi and hi-lo>=1<<30 and file=='//anon'for lo,hi,perms,file,*_ in maps):
  return 'linear: auxiliary memories'
 if any(s in text for s in ['_copy_to_iter','copy_user_enhanced','copy_page_to_iter']):
  matches=[r for r in reads if r[0]<=addr<r[1] and abs(t-r[3])<.02]
  if matches:
   name=min(matches,key=lambda r:abs(t-r[3]))[2]
   if '/proc/' in name or name.endswith('/cgroup'):return 'diagnostic / proc buffers'
   if name.endswith('page.js'):return 'read buffer: source'
   if name.endswith('.lazy-link'):return 'read buffer: link header'
   if name.endswith('.tier0-bodies'):return 'read buffer: deferred bodies'
   if name.endswith('.wasm'):return 'read buffer: unit Wasm'
   return 'read buffer: other'
 for lo,hi,label in regions:
  if lo<=addr<hi:return label
 region=next((m for m in reversed(maps)if m[0]<=addr<m[1]),(0,0,'?','unknown'))
 file=region[3]
 if len(region)>4 and region[1]-region[0] in [8392704,16781312]:
  if region[4]=='baseline':return 'thread stacks'
  if region[1]-region[0]==8392704:return 'GC card table'
 if '.cwasm' in file:return 'native image: executable text'if'x'in region[2]else'native image: metadata / rodata'
 if '.lazy-link' in file:return 'placed data: validation alias'
 if file.endswith('/baseline')or'/nix/store/'in file:return 'ELF image / libraries'
 if '[stack]'in file:return 'thread stacks'
 if 'load_timings' in text or 'report_instance_memory' in text:return 'diagnostic / proc buffers'
 if 'TypeRegistry' in text or 'register_module_types' in text:return 'Wasmtime type registry'
 if 'postcard' in text or 'serde' in text:return 'owned decoded metadata'
 if 'ScriptUnit' in text and 'with_fields' in text:return 'owned unit names'
 if 'lazy::' in text or 'LazyScriptUnit' in text:return 'owned descriptors / restore'
 if 'mark_compact' in text:return 'GC auxiliary metadata'
 if any(s in text for s in ['_rjem','pthread_create','__clone','thread_start']):return 'allocator / thread metadata'
 return 'other host tables / anonymous'
def one(stem):
 q=json.load(open(str(stem)+'.quality.json'))
 if q['throttled']or q['lost']:return None
 trace=pathlib.Path(str(stem)+'.strace');reads,writes=traces(trace) if trace.exists() else ([],[])
 err=pathlib.Path(str(stem)+'.stderr').read_text();regions=[]
 for m in re.finditer(r'linear range: (0x[0-9a-f]+) \+ (0x[0-9a-f]+)',err):
  lo,n=int(m[1],16),int(m[2],16)
  if n:regions.append((lo,lo+n,'Wasm linear memory'))
 m=re.search(r'GC base: (0x[0-9a-f]+), space ranges: Some\(\[\((\d+), (\d+)\), \((\d+), (\d+)\)\]\)',err)
 if m:
  base=int(m[1],16)
  regions=[(base+int(m[a]),base+int(m[a])+int(m[a+1]),label)for a,label in [(2,'GC nursery'),(4,'GC old space')]]+regions
 maps=[];events=[];current=None
 rx=re.compile(r'^\s*(\S+)\s+(\d+)(?:/(\d+))?\s+([\d.]+):\s+(page-faults[^:]*|cycles[^:]*):\s+([0-9a-f]+)(.*)')
 with open(str(stem)+'.txt')as f:
  for line in f:
   m=re.search(r'PERF_RECORD_MMAP2 (-?\d+)/(\d+): \[(0x[0-9a-f]+)\((0x[0-9a-f]+)\).*\]: ([-rwxps]+) (.*)',line)
   if m:maps.append((int(m[3],16),int(m[3],16)+int(m[4],16),m[5],m[6],line.split()[0]));current=None;continue
   m=rx.match(line)
   if m:
    current=None
    if not m[1].startswith(('baseline','ferroscript-gue','jemalloc_bg_thd')):continue
    t=float(m[4])
    addr=int(m[6],16);current={'tid':int(m[3]or m[2]),'t':t,'kind':'fault'if m[5].startswith('page')else'cycle','addr':addr,'tail':m[7],'stack':[],'maps':maps.copy()};events.append(current)
   elif current and line.startswith('\t'):current['stack'].append(line.strip())
 # In untraced joint profiles, contiguous read-copy faults identify the
 # known large inputs without ptrace overhead. Match sizes from the traced
 # pass; short/proc reads stay unassigned rather than guessing a file.
 if not reads:
  group=[];prev={}
  def finish():
   if not group:return
   n=len(group);label='read buffer: source'if n>=512 else 'read buffer: link header'if n>=200 else 'read buffer: unit Wasm'if n>=50 else 'read buffer: deferred bodies'if n>=10 else 'read buffer: small/proc'
   for e in group:e['read_label']=label
   group.clear()
  for e in events:
   if e['kind']!='fault':continue
   copy=any(w in e['tail']+'\n'+'\n'.join(e['stack'])for w in ['_copy_to_iter','copy_page_to_iter','copy_user_enhanced'])
   if copy:
    if group and (e['tid']!=group[-1]['tid']or e['addr']//4096!=group[-1]['addr']//4096+1):finish()
    group.append(e)
   else:finish()
  finish()
 # Align the perf local clock to strace's wall clock using a read-buffer
 # fault. The fault follows read entry; uncertainty is at most that first
 # access latency. Address matching itself does not rely on clock alignment.
 clock_offset=offset;anchor=None
 for e in events:
  if e['kind']!='fault' or '_copy_to_iter'not in '\n'.join(e['stack']):continue
  candidates=[r for r in reads if r[0]<=e['addr']<r[1]]
  if candidates:
   r=candidates[0];clock_offset=r[3]-e['t'];anchor=r[2];break
 reads=[(*r[:3],r[3]-clock_offset)for r in reads]
 writes=[(a-clock_offset,b-clock_offset,text)for a,b,text in writes]
 cut=next((a for a,b,text in writes if re.search(r'ferroscript-load top level\s',text)),None)
 diag=[];begin=None;marks=[]
 for a,b,text in writes:
  if re.search(r' ms total .* ms user ',text):begin=a;marks.append((a,text.split('ferroscript-load ',1)[1].split('  ')[0]))
  if 'rss anon'in text and begin is not None:diag.append((begin,b+.00002));begin=None
 def stage(t):return next((label for at,label in marks if at>=t),'after execution')
 faults=collections.Counter();unique=collections.defaultdict(set);cycles=collections.Counter();callers=collections.defaultdict(collections.Counter);last={}
 for e in events:
  if cut and e['t']>=cut:continue
  if any(lo<=e['t']<=hi for lo,hi in diag):continue
  if e['kind']=='fault':
   c=classify(e['addr'],e['maps'],regions,e['stack'],e['tail'],reads,e['t'])
   if 'read_label'in e and c not in ['GC nursery','GC old space','Wasm linear memory']:c=e['read_label']
   if c=='Wasm linear memory':
    mapping=next((m for m in reversed(e['maps'])if m[0]<=e['addr']<m[1]),(0,0,'',''))
    if '.lazy-link'in mapping[3]:c='linear: placed data'
    elif '.cwasm'in mapping[3]:c='linear: runtime data image'
    else:c='linear: other'
   if c=='other host tables / anonymous':
    st=stage(e['t'])
    if st=='program native':c='script restore / Wasmtime tables'
    elif st=='runtime native':c='Wasmtime runtime metadata'
    elif st=='instantiate':c='instance / GC auxiliary tables'
    elif st=='top level':c='script link / bootstrap host tables'
   faults[c]+=1;unique[c].add(e['addr']//4096);last[e['tid']]=(c,e['t'])
   user=[s for s in e['stack']if not s.startswith('ffff') and '[unknown]'not in s]
   if user:callers[c][user[0].split(' ',1)[-1][:220]]+=1
  else:
   s='\n'.join(e['stack'])+'\n'+e['tail'];prev=last.get(e['tid'])
   if any(k in s for k in ['smaps_','show_smap','show_map_vma','seq_mangle_path','perf_swevent','perf_prepare_sample','perf_output_','get_perf_callchain']):continue
   if any(k in s for k in ['handle_mm_fault','do_user_addr_fault','exc_page_fault']):c=prev[0]if prev and e['t']-prev[1]<.05 else 'fault: unmatched'
   elif any(k in s for k in ['bprm_exec','setup_new_exec','load_elf_binary']):c='exec transition'
   elif 'exit_mmap' in s or 'do_exit'in s:c='final exit'
   elif 'munmap'in s:c='explicit munmap'
   elif 'mprotect'in s:c='mprotect'
   elif 'madvise'in s:c='madvise'
   elif 'mmap'in s:c='mmap'
   elif not any('[kernel.kallsyms]'in line or '([xfs])'in line for line in e['stack']):c='kernel return skid / unresolved'
   elif any(k in s for k in ['filemap_read','xfs_file_read','ksys_read','pread64','_copy_to_iter']):c='file reads outside fault handler'
   elif any(k in s for k in ['file_buffered_write','ksys_write','vfs_write']):c='file/output writes'
   elif any(k in s for k in ['kernel_clone','copy_process','clone3','fork']):c='thread creation'
   elif any(k in s for k in ['futex','schedule','sched_','task_tick','hrtick']):c='scheduling / futex / timer'
   elif any(k in s for k in ['openat','path_open','fstat','statx','getdents','readlink','vfs_getattr']):c='file lookup / stat / directory'
   else:c='other non-fault kernel'
   cycles[c]+=1
 return {'cycle_period':q.get('cycle_period',3000017),'faults':dict(faults),'unique':{k:len(v)for k,v in unique.items()},'cycle_samples':dict(cycles),'callers':{k:v.most_common(3)for k,v in callers.items()},'clock_anchor':anchor,'read_bytes':{pathlib.Path(k).name:sum(r[1]-r[0]for r in reads if r[2]==k)for k in set(r[2]for r in reads)}}
kind=sys.argv[1]if len(sys.argv)>1 else 'full'
result_name=sys.argv[2]if len(sys.argv)>2 else ('attribution-joint.json'if kind=='joint'else'attribution.json')
out={}
for case in P:
 rows=[r for p in sorted((T/kind).glob(case+'.*.quality.json'))if(r:=one(pathlib.Path(str(p).removesuffix('.quality.json'))))]
 if not rows:continue
 keys=set().union(*(r['faults']for r in rows));cy=set().union(*(r['cycle_samples']for r in rows));calls={}
 for k in keys:
  c=collections.Counter()
  for r in rows:c.update(dict(r['callers'].get(k,[])))
  calls[k]=c.most_common(3)
 out[case]={'used_runs':len(rows),'faults_median':{k:statistics.median(r['faults'].get(k,0)for r in rows)for k in sorted(keys)},'unique_virtual_pages_median':{k:statistics.median(r['unique'].get(k,0)for r in rows)for k in sorted(keys)},'cycle_samples':{k:sum(r['cycle_samples'].get(k,0)for r in rows)for k in sorted(cy)},'estimated_kernel_cycles':{k:sum(r['cycle_samples'].get(k,0)*r['cycle_period']for r in rows)/len(rows)for k in sorted(cy)},'callers':calls,'example_read_bytes_requested':rows[0]['read_bytes']}
budget_label='primed5'if kind.startswith('joint-primed')else'final4'if kind=='joint-clean'else'baseline'
baseline=json.load(open(T/budget_label/'receipt.json'))['rows']
for case,r in out.items():
 budget_arm='/all'if kind.endswith('-on')else'/old'if budget_label in ['primed5','final4']else'/default'
 budget=statistics.median(v['cycles:k']for v in baseline[case+budget_arm]['perf'])
 raw=sum(r['estimated_kernel_cycles'].values());r['independent_kernel_cycle_budget']=budget;r['raw_profile_cycles_excluding_observer']=raw
 r['normalized_kernel_cycles']={k:v*budget/raw for k,v in r['estimated_kernel_cycles'].items()}
if kind in ['full','detail','faults']:
 for r in out.values():
  for key in ['cycle_samples','estimated_kernel_cycles','independent_kernel_cycle_budget','raw_profile_cycles_excluding_observer','normalized_kernel_cycles']:r.pop(key,None)
(ROOT/'docs/startup-faults-round2'/result_name).write_text(json.dumps(out,indent=2)+'\n');print(json.dumps({k:{'runs':v['used_runs'],'faults':v['faults_median'],'cycles':v.get('estimated_kernel_cycles',{})}for k,v in out.items()},indent=2))
