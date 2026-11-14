#!/usr/bin/env python3
"""Mutually exclusive kernel stack attribution. Counts are sampled estimates."""
import argparse,collections,json,pathlib,re,statistics,subprocess
from measure import ROOT
a=argparse.ArgumentParser();a.add_argument('--jitter',action='store_true');args=a.parse_args()
out=ROOT/('target/startup-build/kernel-jitter' if args.jitter else 'target/startup-build/kernel');receipt=json.load(open(ROOT/'target/startup-build/kernel/receipt.json'));result={}
def cause(stack):
 s='\n'.join(stack)
 if any(x in s for x in ['bprm_execve','load_elf_binary','setup_new_exec']):return 'exec transition / ELF setup'
 if 'exit_mmap' in s:return 'process exit: address-space teardown'
 if any(x in s for x in ['handle_mm_fault','do_user_addr_fault','exc_page_fault']):
  if '_dl_relocate_object' in s:return 'faults: ELF relocation image pages'
  if any(x in s for x in ['_copy_to_iter','copy_page_to_iter','copy_user_enhanced_fast_string']) and ('ksys_read' in s or 'vfs_read' in s):return 'read destination faults'
  if 'wp_page_copy' in s or 'do_wp_page' in s:return 'faults: copy on write'
  if 'do_anonymous_page' in s:return 'faults: anonymous demand zero'
  if 'filemap_' in s or 'do_read_fault' in s:return 'faults: file backed'
  return 'faults: other'
 if 'munmap' in s or 'do_vmi_munmap' in s:return 'munmap'
 if 'mprotect' in s:return 'mprotect'
 if 'madvise' in s:return 'madvise'
 if 'mmap' in s:return 'mmap'
 if 'clone' in s or 'copy_process' in s:return 'thread creation'
 if 'do_exit' in s:return 'thread exit / remaining exit'
 if 'ksys_read' in s or 'vfs_read' in s:return 'file reads (excluding fault samples)'
 if 'futex' in s:return 'futex / scheduling'
 if any(x in s for x in ['openat','newfstat','statx','readlink','close_fd','futimes','utimens']):return 'file lookup / metadata / close'
 return 'other kernel'
for name in ['empty','page']:
 counts=collections.Counter();callers=collections.defaultdict(collections.Counter);used=0;throttled=[];lost=0
 for p in sorted(out.glob(f'{name}.kernel.*.data')):
  raw=subprocess.check_output(['perf','script','-D','-i',str(p)],text=True,stderr=subprocess.DEVNULL)
  if 'PERF_RECORD_THROTTLE' in raw:throttled.append(p.name);continue
  lost+=raw.count('PERF_RECORD_LOST');used+=1
  text=subprocess.check_output(['perf','script','-i',str(p)],text=True,stderr=subprocess.DEVNULL)
  for block in text.split('\n\n'):
   if 'cycles:k:' not in block:continue
   if args.jitter and not block.splitlines()[0].lstrip().startswith(('baseline ', 'ferroscript-gue ', 'jemalloc_bg_thd ')):continue
   stack=block.splitlines()[1:];c=cause(stack)
   if args.jitter and c=='exec transition / ELF setup':continue
   counts[c]+=1
   user=[s.strip() for s in stack if not s.strip().startswith('ffff') and '[unknown]'not in s]
   if user:callers[c][user[0].split(' ',1)[-1]]+=1
 total=sum(counts.values());stat=receipt['rows'][name]['perf'];cycles=statistics.median(r['cycles:k'] for r in stat)
 result[name]={'used_profiles':used,'excluded_throttled':throttled,'lost_records':lost,'samples':total,'median_stat_kernel_cycles':cycles,'median_stat_user_cycles':statistics.median(r['cycles:u'] for r in stat),'median_kernel_instructions':statistics.median(r['instructions:k'] for r in stat),'causes':{c:{'samples':n,'share':n/total,'estimated_cycles_per_process':(5000003*n/used if args.jitter else cycles*n/total),'top_first_user_frames':callers[c].most_common(5)} for c,n in counts.most_common()}}
(ROOT/('docs/startup-lazy/built-kernel-jitter.json' if args.jitter else 'docs/startup-lazy/built-kernel.json')).write_text(json.dumps(result,indent=2));print(json.dumps(result,indent=2))
