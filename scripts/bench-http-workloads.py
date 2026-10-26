#!/usr/bin/env python3
"""JSON POST and 1 MiB streaming proxy, with shared transport and isolated compilation."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import time
import urllib.request

ROOT=Path(__file__).resolve().parent.parent
spec=importlib.util.spec_from_file_location('gateway',ROOT/'scripts/bench-http-gateway.py')
gateway=importlib.util.module_from_spec(spec);spec.loader.exec_module(gateway)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--server',type=Path,default=ROOT/'target/release/ferroscript-http')
    p.add_argument('--output',type=Path,required=True)
    p.add_argument('--oha',default=shutil.which('oha'));p.add_argument('--deno',default=shutil.which('deno'))
    p.add_argument('--clients',type=int,nargs='+',default=[32,128])
    p.add_argument('--heaps',type=int,nargs='+',default=[2])
    p.add_argument('--order-offset',type=int,default=0,help='rotate engine order across separately controlled rounds')
    p.add_argument('--repetitions',type=int,default=3);p.add_argument('--seconds',type=float,default=5)
    p.add_argument('--diagnostic',action='store_true')
    p.add_argument('--wasm-only',action='store_true')
    p.add_argument('--gc-target-percent',type=int)
    p.add_argument('--gc-idle-ms',type=int)
    p.add_argument("--memory-details", action="store_true", help="diagnostic residency/GC sampling; timings include observer overhead")
    args=p.parse_args()
    if not args.oha or not args.deno or min(args.clients+args.heaps+[args.repetitions,args.seconds])<=0:p.error('invalid settings or missing tools')
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
    if (out/'report.json').exists():p.error('choose a fresh output directory')
    source=ROOT/'examples/http/workloads.js';fixture=ROOT/'examples/http/workloads-upstream.js'
    server=args.server.resolve()
    for path in [source,fixture,Path(__file__),ROOT/'scripts/http_memory.py',ROOT/'scripts/bench-http.py',ROOT/'scripts/bench-http-gateway.py',ROOT/'Cargo.lock']:shutil.copy2(path,out/path.name)
    items=[{'id':i,'quantity':i%7+1,'price':100+i,'label':'item '+str(i)+' café'} for i in range(64)]
    payload={'customer':'café + tea','items':items}
    body=json.dumps(payload,separators=(',',':'),ensure_ascii=False).encode()
    lines=[{'id':x['id'],'amount':x['quantity']*x['price']} for x in items]
    expected=json.dumps({'customer':payload['customer'],'count':len(items),'total':sum(x['amount'] for x in lines),'lines':lines},separators=(',',':'),ensure_ascii=False).encode()
    binary=bytes(range(256))*4096
    cases=[('json',body,expected,'application/json'),('proxy',binary,binary,'application/octet-stream')]
    for name,body,_,_ in cases:(out/(name+'.body')).write_bytes(body)
    report={'complete':False,'runs':[],'settings':{k:str(v) if isinstance(v,Path) else v for k,v in vars(args).items()},
        'protocol':'serial fresh process per route/configuration; 2 workers; HTTP/1.1 keepalive; isolated compiler exits; 0.5s warmup; full-byte validation before/after, status and byte counts during load',
        'limitations':'closed-loop load on shared development host; upstream fixture buffers upload outside measured server, then emits 64 KiB chunks; instrumented runs are diagnostic only',
        'hashes':{str(x.relative_to(ROOT)) if x.is_relative_to(ROOT) else str(x):gateway.common.digest(x) for x in [server,source,fixture,Path(__file__),ROOT/'Cargo.lock']}}
    def save():(out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    upstream=gateway.common.Server(gateway.pin('4,5',[args.deno,'run','--quiet','--no-config','--no-prompt','--allow-net=127.0.0.1',str(fixture)]),out,'upstream')
    try:
        application=out/'application.js';application.write_text('var WORKLOAD_UPSTREAM='+json.dumps(upstream.base)+';\n'+source.read_text())
        configs=[('wasm',h) for h in args.heaps]+([] if args.diagnostic or args.wasm_only else [('quickjs',None)])
        for repetition in range(args.repetitions):
            offset=(repetition+args.order_offset)%len(configs)
            order=configs[offset:]+configs[:offset]
            for clients in args.clients:
                for route,body,expected,content_type in cases:
                    for engine,heap in order:
                        name=f'{engine}-h{heap}-c{clients}-{route}-r{repetition}'
                        command=gateway.pin('2,3',[str(server),'--engine',engine,'--workers','2','--max-requests','512']+
                            (['--isolate-compilation','--gc-heap-mib',str(heap)]+(['--count-allocations'] if args.diagnostic else [])+(['--gc-target-percent',str(args.gc_target_percent)] if args.gc_target_percent is not None else [])+(['--gc-idle-ms',str(args.gc_idle_ms)] if args.gc_idle_ms is not None else []) if engine=='wasm' else ['--quickjs-native-json'])+(['--memory-details'] if args.memory_details else [])+[str(application)])
                        current=gateway.common.Server(command,out,name)
                        try:
                            url=current.base+'/'+route
                            def validate():
                                with gateway.opener.open(urllib.request.Request(url,data=body,headers={'content-type':content_type},method='POST'),timeout=30) as response:
                                    actual=response.read();assert response.status==200 and actual==expected,(route,response.status,len(actual),actual[:200])
                            validate()
                            load=gateway.pin('6,7',[args.oha,'--no-tui','--output-format','json','--worker-threads','2','--http-version','1.1','-w','-t','30s','-c',str(clients),'-m','POST','-T',content_type,'-D',str(out/(route+'.body'))])
                            warm=subprocess.run(load+['-z','0.5s',url],capture_output=True,text=True,check=True,timeout=40)
                            gateway.check_load(json.loads(warm.stdout),len(expected))
                            def snap():return {'time':time.monotonic(),'process':gateway.common.process_metrics(current.process.pid),'metrics':gateway.metrics(current.base),**gateway.common.memory_snapshot(current,args.memory_details)}
                            before=snap()
                            load_command=load+(['-n','100'] if args.diagnostic else ['-z',str(args.seconds)+'s'])+[url]
                            snapshots=[before]
                            with (out/(name+'.oha.json')).open('w') as stdout, (out/(name+'.oha.stderr')).open('w') as stderr:
                                process=subprocess.Popen(load_command,stdout=stdout,stderr=stderr)
                                deadline=time.monotonic()+120
                                try:
                                    while process.poll() is None:
                                        if time.monotonic()>deadline:raise TimeoutError('HTTP load exceeded 120 seconds')
                                        try:process.wait(timeout=.2)
                                        except subprocess.TimeoutExpired:pass
                                        if time.monotonic()-snapshots[-1]['time']>=1:snapshots.append(snap())
                                    assert process.returncode==0
                                finally:
                                    if process.poll() is None:process.kill();process.wait()
                            after=snap();snapshots.append(after)
                            result=json.loads((out/(name+'.oha.json')).read_text());count=gateway.check_load(result,len(expected));validate()
                            deadline=time.monotonic()+10
                            while True:
                                settled=gateway.metrics(current.base)
                                if all(settled[k]==0 for k in ['active_requests','active_inputs','active_fetches','active_io_tasks','active_timers','pending_responses','streaming_responses']):break
                                if time.monotonic()>deadline:raise RuntimeError(('resources did not drain',settled))
                                time.sleep(.05)
                            mb,ma=before['metrics'],after['metrics']
                            row={'engine':engine,'heap_mib':heap,'clients':clients,'route':route,'repetition':repetition,'requests':count,
                                'input_bytes':len(body),'response_bytes':len(expected),'requests_per_second':result['summary']['requestsPerSec'],
                                'p50_ms':result['latencyPercentiles']['p50']*1000,'p99_ms':result['latencyPercentiles']['p99']*1000,
                                'server_cpu_us_per_request':(after['process']['cpu_seconds']-before['process']['cpu_seconds'])*1e6/count,
                                'startup':current.startup,'before':before,'after':after,'snapshots':snapshots,'settled':settled,'load_average':os.getloadavg(),
                                'metrics_per_request':{k:(ma[k]-mb[k])/count for k in ma if isinstance(ma[k],(float,int)) and k in mb}}
                            report['runs'].append(row);save()
                            print(f"{name}: {row['requests_per_second']:.0f} RPS; RSS {after['process']['rss_kib']/1024:.2f} MiB; validated",flush=True)
                        finally:current.close()
        report['complete']=True
    finally:upstream.close();save()


if __name__=='__main__':main()
