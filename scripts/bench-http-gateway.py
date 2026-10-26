#!/usr/bin/env python3
"""Standard-API async gateway: isolated compilation, persistent clients, delayed upstreams."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import time
import urllib.request
import urllib.error

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('common', ROOT/'scripts/bench-http.py')
common = importlib.util.module_from_spec(spec)
spec.loader.exec_module(common)
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def request(base, path, method='GET'):
    try:
        response = opener.open(urllib.request.Request(base+path, method=method), timeout=20)
    except urllib.error.HTTPError as error:
        response = error
    with response:
        return response.status, response.read()


def metrics(base):
    status, body = request(base, '/__ferroscript/metrics')
    assert status == 200, (status, body)
    return json.loads(body)


def expected(query):
    return {'query':query,'count':3,'items':[{'id':1,'name':'one','tags':['a','shared']},
        {'id':2,'name':'two','tags':['shared','b']},{'id':3,'name':'three','tags':['c']}],
        'tags':['a','shared','b','c']}


def validate(base):
    cases=[]
    for path, method, status, body in [
        ('/health','GET',200,{'ok':True}),
        ('/aggregate?q=caf%C3%A9+%2B+tea','GET',200,expected('café + tea')),
        ('/aggregate?q=first&q=second&retry=1','GET',200,expected('first')),
        ('/aggregate?timeout=short&delay=100','GET',504,{'error':'timeout'}),
        ('/aggregate?fail=1','GET',502,{'error':'upstream'}),
        ('/missing','GET',404,'Not found'),('/aggregate','POST',405,'Method not allowed')]:
        actual, data=request(base,path,method)
        parsed=json.loads(data) if isinstance(body,dict) else data.decode()
        assert (actual,parsed)==(status,body), (path,actual,parsed)
        cases.append({'path':path,'method':method,'status':actual,'body':parsed})
    return cases


def pin(cpus, command):
    return ['taskset','-c',cpus]+command


def check_load(result, size):
    assert not result['errorDistribution'], result['errorDistribution']
    assert set(result['statusCodeDistribution']) == {'200'}, result['statusCodeDistribution']
    count=result['statusCodeDistribution']['200']
    assert result['summary']['successRate']==1
    assert result['summary']['totalData']==count*size, result['summary']
    return count


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output',type=Path,default=ROOT/'target/http-features/gateway')
    parser.add_argument('--server',type=Path,default=ROOT/'target/release/ferroscript-http')
    parser.add_argument('--deno',default=shutil.which('deno'))
    parser.add_argument('--oha',default=shutil.which('oha'))
    parser.add_argument('--seconds',type=float,default=5)
    parser.add_argument('--order-offset',type=int,default=0,help='rotate engine order across separately controlled rounds')
    parser.add_argument('--repetitions',type=int,default=3)
    parser.add_argument('--clients',nargs='+',type=int,default=[32,128])
    parser.add_argument('--delays',nargs='+',type=int,default=[0,5])
    parser.add_argument('--heaps',nargs='+',type=int,default=[2,8])
    parser.add_argument('--workers',type=int,default=2)
    parser.add_argument('--server-cpus',default='2,3')
    parser.add_argument('--client-cpus',default='6,7')
    parser.add_argument('--upstream-cpus',default='4,5')
    parser.add_argument('--diagnostic',action='store_true',help='separate 500-request allocation diagnostic, timings not comparable')
    parser.add_argument('--wasm-only',action='store_true')
    parser.add_argument('--gc-target-percent',type=int)
    parser.add_argument('--gc-idle-ms',type=int)
    parser.add_argument("--memory-details", action="store_true", help="diagnostic residency/GC sampling; timings include observer overhead")
    args=parser.parse_args()
    if not args.deno or not args.oha: parser.error('Deno (fixture/oracle) and oha are required')
    if args.seconds<=0 or min(args.clients+args.heaps+[args.workers,args.repetitions])<=0 or min(args.delays)<0: parser.error('invalid settings')
    if any(set(a.split(','))&set(b.split(',')) for a,b in [(args.server_cpus,args.client_cpus),(args.server_cpus,args.upstream_cpus),(args.client_cpus,args.upstream_cpus)]):parser.error('CPU sets must be disjoint')
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
    if (out/'report.json').exists(): parser.error('choose a new output directory')
    server=args.server.resolve()
    source=ROOT/'examples/http/gateway.js';fixture=ROOT/'examples/http/gateway-upstream.js'
    for p in [source,fixture,Path(__file__),ROOT/'scripts/http_memory.py',ROOT/'scripts/bench-http.py',ROOT/'Cargo.lock']:shutil.copy2(p,out/p.name)
    report={'settings':{k:str(v) if isinstance(v,Path) else v for k,v in vars(args).items()},'complete':False,'runs':[],
        'protocol':'serial fresh process per configuration; rotated engines; HTTP/1.1 keepalive; 0.5s warmup; isolated compiler exits before serving; separate pinned shared upstream; full body checks before and after, status and byte counts during load',
        'limitations':'shared development machine; small fixed JSON payloads; closed-loop load; QuickJS uses native Map/Set/JSON, shared guest URL/timers and identical Rust transport; Deno only supplies fixture/oracle',
        'hashes':{p.name:common.digest(p) for p in [server,source,fixture,ROOT/'Cargo.lock',Path(__file__)]},
        'versions':{'wasmtime':'50.0.0','quickjs':'QuickJS-NG 0.16.2 / rquickjs 0.14.0','deno':subprocess.check_output([args.deno,'--version'],text=True).strip(),'oha':subprocess.check_output([args.oha,'--version'],text=True).strip()},
        'machine':{'uname':list(os.uname()),'cpus':os.cpu_count()}}
    def save():
        groups={}
        for row in report['runs']:groups.setdefault((row['engine'],row['heap_mib'],row['clients'],row['delay_ms']),[]).append(row)
        report['medians']=[]
        for (engine,heap,clients,delay),rows in groups.items():
            row={'engine':engine,'heap_mib':heap,'clients':clients,'delay_ms':delay,'samples':len(rows)}
            for key in ['requests_per_second','p50_ms','p99_ms','rss_kib','pss_kib','peak_rss_kib','server_cpu_us_per_request','guest_us_per_request','gc_heap_capacity_bytes','linear_memory_bytes']:
                row[key]=statistics.median(r[key] for r in rows)
            row['rps_range']=[min(r['requests_per_second'] for r in rows),max(r['requests_per_second'] for r in rows)]
            report['medians'].append(row)
        (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    upstream=common.Server(pin(args.upstream_cpus,[args.deno,'run','--quiet','--no-config','--no-prompt','--allow-net=127.0.0.1',str(fixture)]),out,'upstream')
    try:
        application=out/'application.js';application.write_text('var GATEWAY_UPSTREAM='+json.dumps(upstream.base+'/')+';\n'+source.read_text())
        oracle_source=out/'oracle.js';oracle_source.write_text('function serve(handler){Deno.serve({hostname:"127.0.0.1",port:0,onListen:function(a){console.log(JSON.stringify({address:a.hostname+":"+a.port}));}},handler);}\n'+application.read_text())
        oracle=common.Server([args.deno,'run','--quiet','--no-config','--no-prompt','--allow-net=127.0.0.1',str(oracle_source)],out,'oracle')
        try:report['oracle']=validate(oracle.base)
        finally:oracle.close()
        configs=[('wasm',h) for h in args.heaps]+([] if args.diagnostic or args.wasm_only else [('quickjs',None)])
        for repetition in range(args.repetitions):
            offset=(repetition+args.order_offset)%len(configs)
            order=configs[offset:]+configs[:offset]
            for clients in args.clients:
                for delay in args.delays:
                    for engine,heap in order:
                        name=f'{engine}-h{heap}-c{clients}-d{delay}-r{repetition}'
                        command=pin(args.server_cpus,[str(server),'--engine',engine,'--workers',str(args.workers),'--max-requests','512']+
                            (['--isolate-compilation','--gc-heap-mib',str(heap)]+(['--count-allocations'] if args.diagnostic else [])+(['--gc-target-percent',str(args.gc_target_percent)] if args.gc_target_percent is not None else [])+(['--gc-idle-ms',str(args.gc_idle_ms)] if args.gc_idle_ms is not None else []) if engine=='wasm' else ['--quickjs-native-json'])+(['--memory-details'] if args.memory_details else [])+[str(application)])
                        current=common.Server(command,out,name);process=None
                        try:
                            assert validate(current.base)==report['oracle']
                            path='/aggregate?q=tea+%2B+coffee&delay='+str(delay)
                            status,body=request(current.base,path);assert status==200 and json.loads(body)==expected('tea + coffee')
                            load=pin(args.client_cpus,[args.oha,'--no-tui','--output-format','json','--worker-threads','2','--http-version','1.1','-w','-t','10s','-c',str(clients)])
                            warm=subprocess.run(load+['-z','0.5s',current.base+path],capture_output=True,text=True,check=True,timeout=30);check_load(json.loads(warm.stdout),len(body))
                            def snapshot():return {'time':time.monotonic(),'process':common.process_metrics(current.process.pid),'metrics':metrics(current.base),**common.memory_snapshot(current,args.memory_details)}
                            snapshots=[snapshot()]
                            upstream_before=json.loads(request(upstream.base,'/__fixture_metrics')[1])
                            with (out/f'{name}.oha.json').open('w') as stdout,(out/f'{name}.oha.stderr').open('w') as stderr:
                                process=subprocess.Popen(load+(['-n','500'] if args.diagnostic else ['-z',str(args.seconds)+'s'])+[current.base+path],stdout=stdout,stderr=stderr)
                                deadline=time.monotonic()+max(60,args.seconds+30)
                                while process.poll() is None:
                                    if time.monotonic()>deadline:raise RuntimeError('load timeout')
                                    try:process.wait(timeout=0.2)
                                    except subprocess.TimeoutExpired:pass
                                    if time.monotonic()-snapshots[-1]['time']>=1:snapshots.append(snapshot())
                                assert process.returncode==0
                            snapshots.append(snapshot())
                            result=json.loads((out/f'{name}.oha.json').read_text());count=check_load(result,len(body))
                            before,after=snapshots[0],snapshots[-1]
                            upstream_after=json.loads(request(upstream.base,'/__fixture_metrics')[1])
                            assert validate(current.base)==report['oracle']
                            time.sleep(.15);settled=metrics(current.base)
                            for field in ['active_timers','active_inputs','active_fetches','active_io_tasks','pending_responses','streaming_responses']:assert settled[field]==0,(field,settled)
                            row={'engine':engine,'heap_mib':heap,'clients':clients,'delay_ms':delay,'repetition':repetition,'command':command,'startup':current.startup,'snapshots':snapshots,'settled':settled,'upstream_before':upstream_before,'upstream_after':upstream_after,'requests':count,
                                'requests_per_second':result['summary']['requestsPerSec'],'p50_ms':result['latencyPercentiles']['p50']*1000,'p99_ms':result['latencyPercentiles']['p99']*1000,
                                'server_cpu_us_per_request':(after['process']['cpu_seconds']-before['process']['cpu_seconds'])*1e6/count,'guest_us_per_request':(after['metrics']['guest_nanoseconds']-before['metrics']['guest_nanoseconds'])/1000/count,
                                'metrics_per_request':{k:(v-before['metrics'][k])/count for k,v in after['metrics'].items() if isinstance(v,(int,float))},'load_average':os.getloadavg()}
                            for key in ['rss_kib','pss_kib','peak_rss_kib']:row[key]=after['process'][key]
                            for key in ['gc_heap_capacity_bytes','linear_memory_bytes']:row[key]=after['metrics'][key]
                            report['runs'].append(row);save()
                            print(f"{name}: {row['requests_per_second']:.0f} RPS; p99 {row['p99_ms']:.1f} ms; RSS {row['rss_kib']/1024:.2f} MiB; validated",flush=True)
                        finally:
                            if process is not None and process.poll() is None:process.kill();process.wait()
                            current.close()
        assert common.digest(server)==report['hashes'][server.name]
        report['complete']=True
    finally:upstream.close();save()

if __name__=='__main__':main()
