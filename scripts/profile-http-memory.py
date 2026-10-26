#!/usr/bin/env python3
"""Attribute HTTP allocation traffic and resident pages; never use these timings as benchmarks."""
import argparse, hashlib, importlib.util, json, os, re, shutil, struct, subprocess, time, zlib
from pathlib import Path
ROOT=Path(__file__).resolve().parent.parent
spec=importlib.util.spec_from_file_location('gateway', ROOT/'scripts/bench-http-gateway.py')
g=importlib.util.module_from_spec(spec);spec.loader.exec_module(g)
FIELDS=['active_requests','active_inputs','active_fetches','active_io_tasks','active_timers','pending_responses','streaming_responses']

spec=importlib.util.spec_from_file_location('http_memory', ROOT/'scripts/http_memory.py')
memory=importlib.util.module_from_spec(spec);spec.loader.exec_module(memory)
resident=memory.resident
mappings=memory.mappings
compiled_file_cache=memory.compiled_file_cache
resident_categories=memory.resident_categories

def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument('--server',type=Path,default=ROOT/'target/release/ferroscript-http')
    p.add_argument('--output',type=Path,required=True)
    p.add_argument('--workload',choices=['gateway','proxy','json','catalog','stats','empty'],required=True)
    p.add_argument('--requests',type=int,default=1000);p.add_argument('--clients',type=int,default=128)
    p.add_argument('--allocation-sites',action='store_true')
    p.add_argument('--defer-initial-gc',action='store_true',help='sample residency before first GC/census diagnostic, with diagnostics enabled and idle GC disabled; incompatible with allocation-site deltas')
    p.add_argument('--production-residency',action='store_true',help='read-only runtime/OS snapshots with GC event counters and ordinary idle policy; optional final census is separate; production binary recommended')
    p.add_argument('--post-load-census',action='store_true',help='after all production/idle snapshots, force one GC and census; earlier samples remain uncollected')
    p.add_argument('--seconds',type=float,help='production-residency load duration after 0.5s warmup; defaults to fixed request count')
    p.add_argument('--gc-heap-mib',type=int,default=2,help='initial per-worker Wasm heap; capacity may grow (default: 2)')
    p.add_argument('--engine',choices=['wasm','quickjs'],default='wasm')
    p.add_argument('--oha',default=shutil.which('oha'));p.add_argument('--deno',default=shutil.which('deno'))
    a=p.parse_args();assert not a.allocation_sites or a.engine=='wasm'
    assert not (a.defer_initial_gc and a.allocation_sites)
    assert not (a.production_residency and (a.defer_initial_gc or a.allocation_sites))
    assert not a.post_load_census or a.production_residency
    assert a.seconds is None or (a.production_residency and a.seconds > 0)
    assert a.gc_heap_mib > 0 and (a.engine == 'wasm' or a.gc_heap_mib == 2)
    assert a.oha and a.deno and min(a.requests,a.clients)>0
    out=a.output.resolve();out.mkdir(exist_ok=False,parents=True)
    up=server=load=None;report={'complete':False,'settings':{k:str(v) if isinstance(v,Path) else v for k,v in vars(a).items()},'limitations':'diagnostics and optional allocator/Wasm counters perturb scheduling; GC before/after fixed work; no performance conclusions; pagemap measures present pages, not PSS; native live bytes, when tracking is compiled in, exclude direct C allocations and mappings','compiled_cache_accounting':'mincore backing cache plus pagemap file PTEs; deduplicate clean aliases, exclude private COW pages; RSS plus unmapped compiled-cache bytes avoids hiding resident memfd backing; successive non-atomic snapshots, not total system memory or PSS','samples':[]}
    if a.production_residency:
        report['limitations']='read-only worker snapshots plus external smaps/pagemap/mincore; ordinary idle policy; GC event timers enabled, no forced GC before optional final census; sampling perturbs scheduling, timings are not benchmark results; occupancy includes garbage; historical last-GC live size is not current liveness; residency partitions count mapping aliases and are non-atomic'
    report['observer_affinity']=sorted(os.sched_getaffinity(0))
    def save():(out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    try:
        data=None;ctype='application/json'
        if a.workload in ['gateway','proxy','json']:
            fixture='gateway-upstream.js' if a.workload=='gateway' else 'workloads-upstream.js'
            up=g.common.Server(g.pin('4,5',[a.deno,'run','--quiet','--no-config','--no-prompt','--allow-net=127.0.0.1',str(ROOT/'examples/http'/fixture)]),out,'upstream')
            source=('var GATEWAY_UPSTREAM='+json.dumps(up.base+'/')+';\n'+(ROOT/'examples/http/gateway.js').read_text()) if a.workload=='gateway' else ('var WORKLOAD_UPSTREAM='+json.dumps(up.base)+';\n'+(ROOT/'examples/http/workloads.js').read_text())
            route='/aggregate?q=tea+%2B+coffee&delay=5' if a.workload=='gateway' else '/'+a.workload
            if a.workload=='proxy':data=bytes(range(256))*4096;ctype='application/octet-stream';expected=data
            elif a.workload=='json':
                items=[{'id':i,'quantity':i%7+1,'price':100+i,'label':'item '+str(i)+' café'} for i in range(64)]
                data=json.dumps({'customer':'café + tea','items':items},separators=(',',':'),ensure_ascii=False).encode()
                lines=[{'id':x['id'],'amount':x['quantity']*x['price']} for x in items]
                expected=json.dumps({'customer':'café + tea','count':len(items),'total':sum(x['amount'] for x in lines),'lines':lines},separators=(',',':'),ensure_ascii=False).encode()
            else:expected=json.dumps(g.expected('tea + coffee'),separators=(',',':'),ensure_ascii=False).encode()
        elif a.workload in ['catalog','stats']:source=(ROOT/'examples/http/catalog.js').read_text();route='/api/products?limit=10' if a.workload=='catalog' else '/api/stats';expected=None
        else:source="serve(function(){return new Response('ok');});";route='/';expected=b'ok'
        src=out/'application.js';src.write_text(source)
        command=g.pin('2,3',[str(a.server.resolve()),'--workers','2','--max-requests','512','--engine',a.engine]+([] if a.production_residency and not a.post_load_census else ['--memory-diagnostics'])+(['--memory-details'] if a.production_residency else [])+(['--isolate-compilation','--gc-heap-mib',str(a.gc_heap_mib)]+([] if a.production_residency else ['--gc-idle-ms','0']) if a.engine=='wasm' else ['--quickjs-native-json'])+(['--count-allocations'] if a.allocation_sites else [])+[str(src)])
        report['server_command']=command
        server=g.common.Server(command,out,'server');report['startup']=server.startup;report['hashes']={'server':g.common.digest(a.server.resolve()),'application':g.common.digest(src),'driver':g.common.digest(Path(__file__)), 'memory_helper':g.common.digest(ROOT/'scripts/http_memory.py')}
        shutil.copy2(ROOT/'scripts/http_memory.py',out/'http_memory.py')
        shutil.copy2(Path(__file__),out/Path(__file__).name)
        def request():
            req=g.urllib.request.Request(server.base+route,data=data,headers={'content-type':ctype} if data else {})
            with g.opener.open(req,timeout=30) as response:return response.status,response.read()
        status,body=request();assert status==200
        if expected is None:expected=body
        assert body==expected,(status,body[:500],expected[:500])
        report['response_sha256']=hashlib.sha256(expected).hexdigest()
        report['response_bytes']=len(expected)
        def drain():
            deadline=time.monotonic()+20
            while any(g.metrics(server.base)[f] for f in FIELDS):
                assert time.monotonic()<deadline;time.sleep(.02)
        def collect():
            drain();status,body=g.request(server.base,'/__ferroscript/diagnostics/gc',method='POST');assert status==200;return json.loads(body)
        report['initial_gc']=None if a.defer_initial_gc or a.production_residency else collect()
        def snap(label):
            if a.production_residency:
                details=memory.snapshot(server.process.pid,server.base,a.server.resolve())
                assert details['available'], details
                row={'label':label,'time':time.monotonic(),
                     'process':g.common.process_metrics(server.process.pid),
                     'metrics':details['after']['metrics'],'memory_details':details,
                     'guest_resident_bytes':[{'gc':w['gc']['resident_bytes'],'linear':w['linear']['resident_bytes']} for w in details['workers'] if w['engine']=='wasm'],
                     'mappings':details['mappings'],
                     'resident_categories_bytes':details['resident_partition_bytes'],
                     'compiled_file_cache':details['compiled_file_cache'],
                     'rss_plus_unmapped_compiled_cache_bytes':details['rss_plus_unmapped_compiled_cache_bytes']}
                report['samples'].append(row);return row
            metrics=g.metrics(server.base);maps=mappings(server.process.pid)
            workers=metrics['worker_memory'] if 'worker_memory' in metrics else None
            regions=[]
            for i,w in enumerate(report['initial_gc']['workers'] if a.engine=='wasm' and report['initial_gc'] else []):
                # The final collection verifies stable bases; capacities come from each sampled worker.
                cap=metrics['worker_memory'][i]['gc_heap_capacity_bytes']
                regions.append({'gc':resident(server.process.pid,w['gc_heap_base'],cap),'linear':resident(server.process.pid,w['linear_memory_base'],w['linear_memory_bytes'])})
            row={'label':label,'time':time.monotonic(),'process':g.common.process_metrics(server.process.pid),'metrics':metrics,'guest_resident_bytes':regions,'mappings':maps}
            row['resident_categories_bytes']=resident_categories(maps,a.server.resolve())
            row['compiled_file_cache']=compiled_file_cache(server.process.pid,maps) if a.engine=='wasm' else []
            if a.engine=='wasm' and report['startup'].get('isolated_compilation',{}).get('module_transport')=='sealed-file':
                assert row['compiled_file_cache'], 'sealed compiled backing was not accounted for'
            outside=sum(f['unmapped_cached_bytes'] for f in row['compiled_file_cache'])
            row['rss_plus_unmapped_compiled_cache_bytes']=row['process']['rss_kib']*1024+outside
            report['samples'].append(row);return row
        snap('initial')
        extra=[]
        if data:
            payload=out/'body';payload.write_bytes(data);extra=['-m','POST','-T',ctype,'-D',str(payload)]
        load_command=g.pin('6,7',[a.oha,'--no-tui','--output-format','json','--worker-threads','2','--http-version','1.1','-w','-t','30s','-c',str(a.clients)])
        if a.seconds is not None:
            warm=subprocess.run(load_command+['-z','0.5s']+extra+[server.base+route],capture_output=True,text=True,check=True,timeout=60)
            (out/'warmup.json').write_text(warm.stdout)
            report['warmup_requests']=g.check_load(json.loads(warm.stdout),len(expected))
            snap('warm')
        command=load_command+(['-z',str(a.seconds)+'s'] if a.seconds is not None else ['-n',str(a.requests)])+extra+[server.base+route]
        with (out/'load.json').open('w') as stdout,(out/'load.stderr').open('w') as stderr:
            load=subprocess.Popen(command,stdout=stdout,stderr=stderr);deadline=time.monotonic()+max(120,(a.seconds or 0)+60)
            while load.poll() is None:
                assert time.monotonic()<deadline
                time.sleep(.25);snap('load')
            assert load.returncode==0
        report['validated_requests']=g.check_load(json.loads((out/'load.json').read_text()),len(expected))
        assert a.seconds is not None or report['validated_requests']==a.requests
        drain();drained=snap('drained')
        if a.production_residency:
            assert request()==(200,expected),'response changed after load'
            drain()
            for _ in range(3):
                time.sleep(1);snap('idle')
            report['final_gc']=collect() if a.post_load_census else None
            if a.post_load_census:snap('after_final_census')
            report['allocation_deltas_available']=False
            report['complete']=True
            assert g.common.digest(a.server.resolve())==report['hashes']['server']
            print(a.workload,a.engine,'drained RSS MiB',drained['process']['rss_kib']/1024,'resident categories MiB',{k:round(v/1024**2,3) for k,v in drained['resident_categories_bytes'].items()},flush=True)
            return
        present=[]
        if a.defer_initial_gc and a.engine=='wasm':
            # Capture page presence before invoking any GC/census API. Addresses
            # identify regions after that call; no guest memory content is read.
            page=os.sysconf('SC_PAGE_SIZE')
            with open(f'/proc/{server.process.pid}/pagemap','rb',buffering=0) as f:
                for m in drained['mappings']:
                    if m['perms']!='rw-p' or not m.get('Rss'):continue
                    count=(m['end']-m['start'])//page
                    f.seek(m['start']//page*8)
                    for start in range(0,count,65536):
                        length=min(65536,count-start);raw=f.read(length*8)
                        assert len(raw)==length*8
                        present.extend(m['start']+(start+i)*page for i,(value,) in enumerate(struct.iter_unpack('Q',raw)) if value&(1<<63))
            page_file=out/'drained-present-pages.json.zlib'
            page_file.write_bytes(zlib.compress(json.dumps(present).encode()))
            report['resident_page_capture']={'file':page_file.name,'sha256':g.common.digest(page_file),'page_size':page,'scope':'private writable mappings, including file-backed initial linear pages, before first diagnostics GC'}
        report['final_gc']=collect();collected=snap('collected')
        if a.defer_initial_gc and a.engine=='wasm':
            def region(base,length):
                def spans(sample):
                    return [(m['start'],m['end'],m['perms'],m['path']) for m in sample['mappings'] if m['start']<base+length and m['end']>base]
                before=spans(drained);after=spans(collected)
                assert before==after and before, 'mapping changed during final census'
                assert before[0][2]=='rw-p'
                return sum(base<=address<base+length for address in present)*page
            for i,w in enumerate(report['final_gc']['workers']):
                cap=drained['metrics']['worker_memory'][i]['gc_heap_capacity_bytes']
                assert cap==w['gc_heap_capacity_bytes'],'GC changed heap capacity during final census'
                drained['guest_resident_bytes'].append({'gc':region(w['gc_heap_base'],cap),'linear':region(w['linear_memory_base'],w['linear_memory_bytes'])})
            report['residency_protocol']='initial and load samples precede the first GC/census diagnostic; exact drained guest residency is reconstructed from captured writable pagemap entries and verified stable VMA bounds'

        for x,y in (zip(report['initial_gc']['workers'],report['final_gc']['workers']) if a.engine=='wasm' and report['initial_gc'] else []):
            assert x['gc_heap_base']==y['gc_heap_base'] and x['linear_memory_base']==y['linear_memory_base'],'mapping moved; sampled attribution invalid'
        sites={};calls={};hostbytes=hostcount=0
        for before,after in (zip(report['initial_gc']['workers'],report['final_gc']['workers']) if a.engine=='wasm' and report['initial_gc'] else []):
            for key,value in after['allocation_sites'].items():sites[key]=sites.get(key,0)+value-before['allocation_sites'][key]
            for key,value in after.get('allocation_factory_calls',{}).items():calls[key]=calls.get(key,0)+value-before['allocation_factory_calls'][key]
            hostbytes+=after['host_input_allocation_bytes']-before['host_input_allocation_bytes'];hostcount+=after['host_input_allocations']-before['host_input_allocations']
        report['factory_calls_per_request']={k:v/a.requests for k,v in calls.items() if v}
        report['sites_per_request']={k:v/a.requests for k,v in sites.items() if v};report['host_gc_per_request']={'bytes':hostbytes/a.requests,'count':hostcount/a.requests} if report['initial_gc'] is not None else None
        report['allocation_deltas_available']=bool(report['initial_gc'] is not None and a.engine=='wasm' and a.allocation_sites)
        report['complete']=True
        print(a.workload,'RSS MiB',report['samples'][-2]['process']['rss_kib']/1024,'Rust live MiB',(report['samples'][-2]['metrics']['rust_allocator']['live_requested_bytes']/1024**2 if 'rust_allocator' in report['samples'][-2]['metrics'] else 'unavailable'),'guest live KiB',sum(w['live_after_gc_bytes'] for w in report['final_gc']['workers'])/1024,flush=True)
    finally:
        if load and load.poll() is None:load.kill();load.wait()
        if server:server.close()
        if up:up.close()
        save()
if __name__=='__main__':main()
