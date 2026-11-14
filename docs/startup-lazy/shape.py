#!/usr/bin/env python3
"""Record Wasmtime's canonical runtime counts and exact instruction subphases."""
import json,os,pathlib,subprocess
from measure import ROOT,PROGRAMS
variants={
 'size-base':('experiment',{}),'fn256':('experiment',{'STARTUP_PAD_FUNCTIONS':'256'}),'fn1024':('experiment',{'STARTUP_PAD_FUNCTIONS':'1024'}),
 'global256':('experiment',{'STARTUP_PAD_GLOBALS':'256'}),'global1024':('experiment',{'STARTUP_PAD_GLOBALS':'1024'}),
 'web-none':('experiment',{'STARTUP_WEB_GROUPS':'none'}),'web-four':('experiment',{'STARTUP_WEB_GROUPS':'four'}),
 'text0':('experiment',{'STARTUP_PAD_TEXT':'0'}),'text1024':('experiment',{'STARTUP_PAD_TEXT':'1024'}),'text4096':('experiment',{'STARTUP_PAD_TEXT':'4096'}),
 'type-base':('experiment-final',{}),'type128':('experiment-final',{'STARTUP_PAD_TYPES':'128'}),'type512':('experiment-final',{'STARTUP_PAD_TYPES':'512'}),
 'v7-base':('experiment-v7',{}),'private-fn256':('experiment-v7',{'STARTUP_PAD_PRIVATE':'1','STARTUP_PAD_FUNCTIONS':'256'}),'private-fn1024':('experiment-v7',{'STARTUP_PAD_PRIVATE':'1','STARTUP_PAD_FUNCTIONS':'1024'}),
 'private-global256':('experiment-v7',{'STARTUP_PAD_PRIVATE':'1','STARTUP_PAD_GLOBALS':'256'}),'private-global1024':('experiment-v7',{'STARTUP_PAD_PRIVATE':'1','STARTUP_PAD_GLOBALS':'1024'}),
 'skip-web-early':('experiment-v7',{'STARTUP_SKIP_INSTALL':'fs_web_exc_install,fs_web_evt_install,fs_web_abort_install,fs_web_b64_install,fs_web_clone_install'})}
for label,(binary,overrides) in variants.items():
 out=ROOT/'target/startup-lazy'/label
 env={**os.environ,'FERROSCRIPT_CACHE_DIR':str(ROOT/'target/startup-lazy/cache'/label/'empty-tiered'),'STARTUP_PROBE':'1',**overrides}
 with (out/'empty-tiered.phase-0.txt').open('w') as log:
  subprocess.run(['taskset','-c','14',str(ROOT/'target/startup-lazy/bin'/binary),'run','--tiered',str(PROGRAMS['empty'])],env=env,stdout=subprocess.DEVNULL,stderr=log,check=True)
 print(label,flush=True)
