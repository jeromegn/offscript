#!/usr/bin/env python3
"""Sequential clean-commit builds in a disposable cost worktree; wrapper only.
The outer foreground scope provides the overall timeout. No process signals.
"""
import argparse,json,pathlib,shutil,subprocess
p=argparse.ArgumentParser();p.add_argument('--worktree',required=True);p.add_argument('--out',required=True);p.add_argument('--logs',required=True);a=p.parse_args()
worktree=pathlib.Path(a.worktree).resolve();logs=pathlib.Path(a.logs).resolve();out=pathlib.Path(a.out).resolve();logs.mkdir(parents=True,exist_ok=True)
stages=[('base','756a8bd8'),('locale','41428702'),('values','7f389842'),('displayNames','9325d0f8'),('segmenter','43770113'),('duration','b2719fda'),('region','e8f40ffd'),('lazy','bb996f98')];results={}
final=subprocess.check_output(['git','rev-parse','HEAD'],cwd=pathlib.Path(__file__).resolve().parents[3],text=True).strip()
stages.append(('review',final))
for name,commit in stages:
 subprocess.run(['git','checkout','--detach',commit],cwd=worktree,check=True,stdout=subprocess.DEVNULL)
 revision=subprocess.check_output(['git','rev-parse','HEAD'],cwd=worktree,text=True).strip();results[name]={'revision':revision}
 for mode in ('default','all'):
  command=['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0','--','timeout','1800','scripts/agent-cargo.sh','build','--bin','ferroscript']
  if mode=='all':command+=['--features','intl-all-locales']
  with (logs/f'{name}-{mode}-build.log').open('w') as log:subprocess.run(command,cwd=worktree,stdout=log,stderr=subprocess.STDOUT,check=True,timeout=1850)
  # These output identities are recorded by the preceding round's size
  # measurements for the same pinned compiler/profile/features. Assert the
  # expected size class, rather than guessing from modification timestamps.
  directory='ferroscript-intl-host-e9abc872959c0575' if mode=='all' else 'ferroscript-intl-host-7dc8e933cece3c9e'
  blob=worktree/'target/test262/build'/directory/'out/intl-data.bin'
  assert (blob.stat().st_size>10_000_000)==(mode=='all')
  binary=worktree/'target/test262/ferroscript';auxiliary=worktree/'crates/intl-host/data/locale-aliases.txt';aux_bytes=auxiliary.stat().st_size if auxiliary.exists() else 0
  results[name][mode]={'data':blob.stat().st_size+aux_bytes+(756 if 'LocaleDirectionality' in (worktree/'crates/intl-host/lib.rs').read_text() else 0),'baked_direction':756 if 'LocaleDirectionality' in (worktree/'crates/intl-host/lib.rs').read_text() else 0,'blob':blob.stat().st_size,'auxiliary':aux_bytes,'binary':binary.stat().st_size,'blob_path':str(blob)}

  if name in ('base','review'):shutil.copy2(binary,logs/(f'ferro-base-{mode}' if name=='base' else f'ferro-{mode}'))
  print(name,mode,results[name][mode],flush=True);out.write_text(json.dumps(results,indent=2)+'\n')
