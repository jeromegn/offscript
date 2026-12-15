#!/usr/bin/env python3
"""Reproduce this lane's local WebAssembly study. No downloads or external assembler.

All artifacts stay under --out. Uses existing binaries; builds must be done with
scripts/agent-cargo.sh. Each run is foreground, scoped, pinned and time limited.
Instruction deltas include the loop; zero-work runs remove startup and warmup.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import statistics
import subprocess
import time
# Shared bench inputs, probes and tools; override with $OFFSCRIPT_AGENT_ROOT.
AGENT_ROOT = Path(os.environ.get('OFFSCRIPT_AGENT_ROOT') or '/data/ferro-agents')

NODE = '/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node'

ENCODER = r'''
function u(n){var a=[];do{var b=n&127;n=Math.floor(n/128);a.push(b|(n?128:0))}while(n);return a}
function join(parts){var n=0;for(var i=0;i<parts.length;i++)n+=parts[i].length;var b=new Uint8Array(n),at=0;for(var i=0;i<parts.length;i++){b.set(parts[i],at);at+=parts[i].length}return b}
function sec(id,b){return join([[id],u(b.length),b])}
function str(s){var b=[];for(var i=0;i<s.length;i++)b.push(s.charCodeAt(i));return u(b.length).concat(b)}
function exp(s,k,n){return str(s).concat([k],u(n))}
function body(c){var b=[0].concat(c,[11]);return u(b.length).concat(b)}
var magic=[0,97,115,109,1,0,0,0];
'''
CALLS = r'''
var addBody=body([32,0,32,1,106]);
// loop(n): i and sum are locals 1/2. The loop calls JS add(i & 1023,1).
var loopCode=[1,2,127,2,64,3,64,32,1,32,0,78,13,1,32,2,32,1,65,255,7,113,65,1,16,0,106,33,2,32,1,65,1,106,33,1,12,0,11,11,32,2,11];
var loopBody=u(loopCode.length).concat(loopCode);
var bytes=join([magic,sec(1,[2,96,2,127,127,1,127,96,1,127,1,127]),sec(2,[1].concat(str('env'),str('add'),[0,0])),sec(3,[2,0,1]),sec(7,[2].concat(exp('add',0,1),exp('loop',0,2))),sec(10,join([[2],addBody,loopBody]))]);
var e=new WebAssembly.Instance(new WebAssembly.Module(bytes),{env:{add:function(a,b){return a+b}}}).exports;
function exportLoop(n){var sum=0;for(var i=0;i<n;i++)sum+=e.add(i&1023,1);return sum}
function importLoop(n){return e.loop(n)}
'''
COMPILE = r'''
// 4096 functions, each with 82 i32.const 1 / i32.add pairs: ~1 MiB of CODE,
// not padding or a downloaded application. No quadratic JS concatenations.
function synthetic(count,repeats,expose){
 var c=new Uint8Array(2+3*repeats);c.set([32,0]);for(var i=0;i<repeats;i++)c.set([65,1,106],2+3*i);var b=join([u(c.length+2),[0],c,[11]]),head=u(count);
 var code=new Uint8Array(head.length+count*b.length);code.set(head,0);
 for(var i=0;i<count;i++)code.set(b,head.length+i*b.length);
 var funcs=new Uint8Array(head.length+count);funcs.set(head,0);
 var parts=[magic,sec(1,[1,96,1,127,1,127]),sec(3,funcs)];
 if(expose){var exports=[u(count)];for(var i=0;i<count;i++)exports.push(exp('f'+i,0,i));parts.push(sec(7,join(exports)))}
 parts.push(sec(10,code));return join(parts);
}
'''

COMPUTE = r'''
function s(n){var a=[];while(true){var b=n&127;n=n>>7;var done=(n===0&&!(b&64))||(n===-1&&(b&64));a.push(b|(done?0:128));if(done)return a}}
function make(which){
 var c;
 if(which==='tight')c=join([[1,2,127,32,0,33,1,65,1,33,2,2,64,3,64,32,1,69,13,1,32,2,65],s(1664525),[108,65],s(1013904223),[106,33,2,32,1,65,1,107,33,1,12,0,11,11,32,2,11]]);
 else c=join([[1,3,127,2,64,3,64,32,1,32,0,78,13,1,32,1,65,2,116,65],s(2097148),[113,33,3,32,3,32,3,40,2,0,32,1,115,34,2,54,2,0,32,1,65,1,106,33,1,12,0,11,11,32,2,11]]);
 return join([magic,sec(1,[1,96,1,127,1,127]),sec(3,[1,0]),sec(5,[1,1,32,32]),sec(7,[1].concat(exp('run',0,0))),sec(10,join([[1],u(c.length),c]))]);
}
'''

def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--candidate', default='target/test262/offscript')
    p.add_argument('--baseline', default='target/web-assembly-study/baseline-92860212')
    p.add_argument('--node', default=NODE)
    p.add_argument('--page', default=str(AGENT_ROOT / 'shared-bench/page.js'))
    p.add_argument('--out', default='target/web-assembly-study/bench')
    p.add_argument('--phase', choices=['all','presence','calls','compile','code','compute'], default='all')
    p.add_argument('--execution',choices=['native','tiered'],default='native')
    p.add_argument('--tier-threshold',type=str,help='Only for --execution tiered; default 1000')
    p.add_argument('--profile', default='release', help='Build profile of the supplied binaries')
    p.add_argument('--compiler', choices=['quick','full'],default='quick')
    p.add_argument('--export-arguments',choices=['small','fractional','large'],default='small')
    p.add_argument('--expose-memory',action='store_true',help='Keep a memory.buffer view alive during call probes')
    p.add_argument('--node-eager', action='store_true', help='Also measure Node eager optimizing compilation')
    p.add_argument('--runs', type=int, default=5)
    p.add_argument('--iterations', type=int, default=2_000_000)
    p.add_argument('--warmup-calls',type=int,default=1,help='Use 100 for steady tiered calls; 1 reproduces the original second invocation')
    p.add_argument('--cpu', default='2')
    p.add_argument('--max-load', type=float, help='Wait for a quiet host before measured runs')
    a = p.parse_args()
    out = Path(a.out).resolve(); out.mkdir(parents=True, exist_ok=True)
    candidate = str(Path(a.candidate).resolve()); baseline = str(Path(a.baseline).resolve())
    env = dict(os.environ, OFFSCRIPT_CACHE_DIR=str(out/'cache'))
    env.pop('OFFSCRIPT_TIER_THRESHOLD',None)
    env.pop('OFFSCRIPT_LAZY',None)
    if a.tier_threshold is not None:
        if a.execution!='tiered':p.error('--tier-threshold requires --execution tiered')
        env['OFFSCRIPT_TIER_THRESHOLD']=a.tier_threshold
    execution_args=['--tiered'] if a.execution=='tiered' else []
    env.pop('OFFSCRIPT_WASM_TRACE', None)
    env['OFFSCRIPT_WASM_COMPILER']=a.compiler
    env['LC_ALL']='C'
    results = {'profile':a.profile,'execution':a.execution,'tier_threshold':a.tier_threshold, 'author_compiler':a.compiler,
               'cpu':a.cpu, 'runs':a.runs,'warmup_calls':a.warmup_calls, 'iterations':a.iterations, 'load_at_start':list(os.getloadavg()), 'measurements':{}}
    results['binaries']={label:{'path':path,'sha256':hashlib.file_digest(open(path,'rb'),'sha256').hexdigest()} for label,path in [('candidate',candidate),('baseline',baseline),('node',a.node)]}
    results['rayon_num_threads']=env.get('RAYON_NUM_THREADS')
    results['export_arguments']=a.export_arguments
    results['exposed_memory']=a.expose_memory
    serial = 0

    def run(command, label, measured=True):
        nonlocal serial
        if measured and a.max_load is not None:
            while os.getloadavg()[0] > a.max_load:
                print(f'waiting for quiet host: load={os.getloadavg()}', flush=True)
                time.sleep(5)
        serial += 1
        stem = out/f'{serial:03}-{label}'
        metrics = stem.with_suffix('.perf')
        timing = stem.with_suffix('.time')
        cmd = ['systemd-run','--user','--scope','-q','-p','MemoryMax=24G','-p','MemorySwapMax=0',
               '--','timeout','300','taskset','-c',a.cpu]
        if measured:
            cmd += ['perf','stat','-e','instructions:u,task-clock','-o',str(metrics),
                    shutil.which('time') or 'time','-f','%e %U %S %M','-o',str(timing)]
        started = time.monotonic()
        completed = subprocess.run(cmd+command,env=env,text=True,capture_output=True,timeout=330)
        stem.with_suffix('.log').write_text(completed.stdout+completed.stderr)
        if completed.returncode:
            raise RuntimeError(f'{label}: exit {completed.returncode}: {completed.stdout}{completed.stderr}')
        record = {'wall_seconds':time.monotonic()-started,'stdout':completed.stdout.strip(), 'load':list(os.getloadavg())}
        if measured:
            perf_text=metrics.read_text()
            record['instructions']=int(re.search(r'([0-9,]+)\s+instructions:u',perf_text)[1].replace(',',''))
            record['duration_ns']=round(float(re.search(r'([0-9.]+) seconds time elapsed',perf_text)[1])*1e9)
            record['cpu_ms']=float(re.search(r'([0-9.]+) msec task-clock',perf_text)[1])
            wall,user,system,rss = timing.read_text().strip().split()
            record.update(process_seconds=float(wall),user_seconds=float(user),system_seconds=float(system),max_rss_kib=int(rss))
        compiled=list(re.finditer(r'WebAssembly compiled: bytes=(\d+) functions=(\d+) host_entries=(\d+) text_bytes=(\d+)',completed.stderr))
        if compiled:
            record['native']=dict(zip(['input_bytes','functions','host_entries','text_bytes'],map(int,compiled[-1].groups())))
            layout=list(re.finditer(r'WebAssembly layout: ([^\n]+)',completed.stderr))
            if layout:record['host_layout']=dict((k,int(v)) for k,v in re.findall(r'(\w+)=(\d+)',layout[-1][1]))
        return record

    def save():
        (out/'results.json').write_text(json.dumps(results,indent=2)+'\n')

    if a.phase in ('all','presence'):
        empty = out/'empty.js'; empty.write_text('// Empty presence probe.\n')
        for name,script in [('empty',str(empty)),('page',str(Path(a.page).resolve()))]:
            commands = {'baseline':[baseline,'run',script,'--tiered'], 'candidate':[candidate,'run',script,'--tiered']}
            # Prepopulate each binary's exact runtime/unit/native caches.
            for kind,cmd in commands.items():
                print(f'warm {name} {kind}',flush=True);run(cmd,f'{name}-{kind}-warm',False)
            rows = {'baseline':[],'candidate':[]}
            for i in range(a.runs):
                for kind in (['baseline','candidate'] if i%2==0 else ['candidate','baseline']):
                    print(f'presence {name} {kind} {i+1}',flush=True)
                    rows[kind].append(run(commands[kind],f'{name}-{kind}-{i}'))
            results['measurements']['presence_'+name]=rows;save()
    if a.phase in ('all','calls'):
        calls=CALLS.replace('e.add(i&1023,1)',{'small':'e.add(i&1023,1)','fractional':'e.add((i&1023)+0.5,1.5)','large':'e.add((i&1023)+1073741824,1)'}[a.export_arguments])
        if a.expose_memory:
            calls=calls.replace("sec(3,[2,0,1]),sec(7,[2].concat(exp('add',0,1),exp('loop',0,2)))", "sec(3,[2,0,1]),sec(5,[1,1,1,2]),sec(7,[3].concat(exp('add',0,1),exp('loop',0,2),exp('memory',2,0)))")
            calls=calls.replace('.exports;\nfunction exportLoop','.exports;\nvar heldBuffer=e.memory.buffer;\nfunction exportLoop')
        for direction,fn in [('export','exportLoop'),('import','importLoop')]:
            files={}
            for count in [0,a.iterations]:
                file=out/f'calls-{direction}-{count}.js'
                file.write_text(ENCODER+calls+f'\nvar work={fn};for(var warm=0;warm<{a.warmup_calls};warm++)work(10000);var clock=performance;clock.now();var start=clock.now();var answer=work({count});var elapsed=clock.now()-start;console.log("BENCH",answer,elapsed);\n')
                files[count]=str(file)
            rows={'candidate':[],'node':[]}
            for kind,binary in [('candidate',candidate),('node',a.node)]:
                for file in files.values():
                    cmd=[binary,'run',file,*execution_args] if kind=='candidate' else [binary,file]
                    run(cmd,f'calls-{direction}-{kind}-warm',False)
            for i in range(a.runs):
                for kind,binary in ([('candidate',candidate),('node',a.node)] if i%2==0 else [('node',a.node),('candidate',candidate)]):
                    pair={}
                    for count in [0,a.iterations]:
                        print(f'calls {direction} {kind} {count} {i+1}',flush=True)
                        cmd=[binary,'run',files[count],*execution_args] if kind=='candidate' else [binary,files[count]]
                        pair[str(count)]=run(cmd,f'calls-{direction}-{kind}-{count}-{i}')
                    pair['instructions_per_call']=(pair[str(a.iterations)]['instructions']-pair['0']['instructions'])/a.iterations
                    match=re.search(r'BENCH\s+\S+\s+(\S+)',pair[str(a.iterations)]['stdout'])
                    pair['nanoseconds_per_call']=float(match[1])*1e6/a.iterations
                    rows[kind].append(pair)
            results['measurements']['calls_'+direction]=rows;save()
    if a.phase in ('all','compile'):
        for size,count,repeats in [('small',1,1),('many',4096,82),('few',16,21500)]:
            file=out/f'compile-{size}.js'
            file.write_text(ENCODER+COMPILE+f'\nvar bytes=synthetic({count},{repeats});var WA=WebAssembly;new WA.Module(new Uint8Array(magic));var clock=performance;clock.now();var start=clock.now();var compiled=new WA.Module(bytes);var elapsed=clock.now()-start;console.log("COMPILE",bytes.length,elapsed);\n')
            commands={'candidate':[candidate,'run',str(file),*execution_args],'node':[a.node,str(file)]}
            if a.node_eager:
                commands['node_eager']=[a.node,'--no-wasm-lazy-compilation','--no-liftoff',str(file)]
            rows={kind:[] for kind in commands}
            for kind,cmd in commands.items():
                run(cmd,f'compile-{size}-{kind}-warm',False)
            for i in range(a.runs):
                order=list(commands.items())
                if i%2:order.reverse()
                for kind,cmd in order:
                    print(f'compile {size} {kind} {i+1}',flush=True)
                    rec=run(cmd,f'compile-{size}-{kind}-{i}')
                    match=re.search(r'COMPILE\s+(\d+)\s+(\S+)',rec['stdout'])
                    rec.update(module_bytes=int(match[1]),compile_ms=float(match[2]));rows[kind].append(rec)
            results['measurements']['compile_'+size]=rows;save()
    if a.phase in ('all','compute'):
        for shape in ['tight','memory']:
            files={}
            for count in [0,a.iterations]:
                file=out/f'compute-{shape}-{count}.js'
                file.write_text(ENCODER+COMPUTE+f"\nvar bytes=make('{shape}');var module=new WebAssembly.Module(bytes);var f=new WebAssembly.Instance(module).exports.run;f(10000);var clock=performance;clock.now();var start=clock.now();var sum=f({count});console.log('COMPUTE',sum,clock.now()-start);\n")
                files[count]=str(file)
            rows={'candidate':[],'node':[]}
            for kind,binary in [('candidate',candidate),('node',a.node)]:
                for file in files.values():
                    run([binary,'run',file,*execution_args] if kind=='candidate' else [binary,file],f'compute-{shape}-{kind}-warm',False)
            for i in range(a.runs):
                order=[('candidate',candidate),('node',a.node)]
                if i%2:order.reverse()
                for kind,binary in order:
                    pair={}
                    for count,file in files.items():
                        print(f'compute {shape} {kind} {count} {i+1}',flush=True)
                        pair[str(count)]=run([binary,'run',file,*execution_args] if kind=='candidate' else [binary,file],f'compute-{shape}-{kind}-{count}-{i}')
                    pair['instructions_per_call']=(pair[str(a.iterations)]['instructions']-pair['0']['instructions'])/a.iterations
                    pair['nanoseconds_per_call']=float(re.search(r'COMPUTE\s+\S+\s+(\S+)',pair[str(a.iterations)]['stdout'])[1])*1e6/a.iterations
                    rows[kind].append(pair)
            results['measurements']['compute_'+shape]=rows;save()
    if a.phase in ('all','code'):
        rows={}
        env['OFFSCRIPT_WASM_TRACE']='1'
        for expose,label in [(False,'internal'),(True,'exported')]:
            file=out/f'code-{label}.js'
            file.write_text(ENCODER+COMPILE+f'\nvar bytes=synthetic(4096,82,{str(expose).lower()});var compiled=new WebAssembly.Module(bytes);console.log("CODE",bytes.length);\n')
            print(f'code {label}',flush=True)
            rows[label]=[run([candidate,'run',str(file),*execution_args],f'code-{label}',False)]
        env.pop('OFFSCRIPT_WASM_TRACE',None)
        results['measurements']['code']=rows;save()
    print(json.dumps({key:{kind:{field:statistics.median([r[field] for r in rows]) for field in ['instructions','duration_ns','cpu_ms','process_seconds','max_rss_kib','instructions_per_call','nanoseconds_per_call','compile_ms'] if rows and field in rows[0]} for kind,rows in value.items()} for key,value in results['measurements'].items()},indent=2),flush=True)

if __name__=='__main__':
    main()
