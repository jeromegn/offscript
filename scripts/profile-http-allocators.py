#!/usr/bin/env python3
"""Allocator-native statistics, Rust requested bytes and kernel/Wasm residency.

Diagnostic only: run separately from throughput measurements. Never forces
collection, flushing, purging or trimming. Rust requested-byte counters remain
available even when an allocator release build omits per-allocation statistics.
"""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import socket
import tempfile
import time
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('idle', ROOT/'scripts/bench-http-idle.py')
idle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(idle)
g = idle.g


def native_stats(prefix, pid):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(30)
        sock.connect(prefix+'.'+str(pid))
        sock.sendall(b'S')
        chunks = []
        while chunk := sock.recv(65536): chunks.append(chunk)
    header, raw = b''.join(chunks).split(b'\n', 1)
    result = json.loads(header)
    assert result['pid'] == pid and not result['forced_reclamation']
    if result['allocator'] == 'glibc':
        root = ET.fromstring(raw)
        totals = {e.tag+'_'+e.attrib.get('type',''): int(e.attrib['size'])
                  for e in root if e.tag != 'heap' and 'size' in e.attrib}
        result.update(raw_xml=raw.decode(), totals_bytes=totals,
                      arena_count=len(root.findall('heap')),
                      free_arena_chunk_bytes=totals.get('total_fast',0)+totals.get('total_rest',0),
                      allocation_counters_exact=False)
    else:
        result['raw'] = json.loads(raw)
        if result['allocator'] == 'mimalloc':
            # Zero allocation counters in MI_STAT=0 are unavailable, not zero live memory.
            result['requested_total_counter_available'] = result['raw']['malloc_requested']['total'] > 0
            result['requested_current_is_live_bytes'] = False
            result['live_bytes_source'] = 'Use separate Rust tracking counters; do not treat mimalloc malloc_requested.current as live bytes'
    return result


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('--server', type=Path, required=True)
    p.add_argument('--burst-client', type=Path, required=True)
    p.add_argument('--probe', type=Path, required=True)
    p.add_argument('--allocators', type=Path, required=True)
    p.add_argument('--mimalloc-stats', type=Path, help='optional diagnostic library override; never used in timed benchmarks')
    p.add_argument('--deno', required=True)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--cases', nargs='+', default=['products32','json128','gateway128','proxy128'])
    p.add_argument('--engines', nargs='+', default=['wasm','quickjs'])
    p.add_argument('--idle-tail', type=float, default=15)
    args = p.parse_args()
    out = args.output.resolve(); out.mkdir(parents=True,exist_ok=True)
    assert not (out/'report.json').exists(), 'choose a fresh output directory'
    binary, probe, client_binary = args.server.resolve(), args.probe.resolve(), args.burst_client.resolve()
    allocators = json.loads(args.allocators.read_text())
    report = {'complete':False, 'runs':[], 'diagnostic_only':True,
              'protocol':'2 workers, isolated compiler, native trim disabled; 5s persistent-client load; '
                         'sample under load, drained, 3s and 15s idle, then disconnect clients and wait 2s; '
                         'Rust-requested bytes + allocator-native counters + kernel/guest residency; '
                         'no forced reclamation; stats sampling itself can allocate/wake host threads',
              'hashes':{str(x):g.common.digest(x) for x in [binary,probe,client_binary,Path(__file__),
                  ROOT/'scripts/http_memory.py', ROOT/'scripts/bench-http.py',
                  ROOT/'scripts/bench-http-idle.py', ROOT/'scripts/native-allocator-probe.c']}}
    if args.mimalloc_stats:
        report['mimalloc_override_sha256'] = g.common.digest(args.mimalloc_stats.resolve())
    def save(): (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
    upstreams=[]
    try:
        for fixture in ['workloads','gateway']:
            upstreams.append(g.common.Server(g.pin('4,5',[args.deno,'run','--quiet','--no-config','--no-prompt',
                '--allow-net=127.0.0.1',str(ROOT/'examples/http'/f'{fixture}-upstream.js')]),out,fixture+'-upstream'))
        sources={}
        for name,prefix in [('catalog',''),('workloads','var WORKLOAD_UPSTREAM='+json.dumps(upstreams[0].base)+';\n'),
                            ('gateway','var GATEWAY_UPSTREAM='+json.dumps(upstreams[1].base+'/')+';\n')]:
            source=out/(name+'.js');source.write_text(prefix+(ROOT/'examples/http'/(name+'.js')).read_text());sources[name]=source
        compact=lambda v:json.dumps(v,separators=(',',':'),ensure_ascii=False).encode()
        items=[{'id':i,'quantity':i%7+1,'price':100+i,'label':'item '+str(i)+' café'} for i in range(64)]
        lines=[{'id':x['id'],'amount':x['quantity']*x['price']} for x in items]
        data=bytes(range(256))*4096
        cases={'products32':('catalog',idle.catalog.ROUTES['products'],32,None,
                           compact(next(x[3] for x in idle.catalog.CASES if x[1]==idle.catalog.ROUTES['products']))+b'\n',''),
               'json128':('workloads','/json',128,compact({'customer':'café + tea','items':items}),
                          compact({'customer':'café + tea','count':64,'total':sum(x['amount'] for x in lines),'lines':lines}),'application/json'),
               'gateway128':('gateway','/aggregate?q=tea+%2B+coffee&delay=5',128,None,compact(g.expected('tea + coffee')),''),
               'proxy128':('workloads','/proxy',128,data,data,'application/octet-stream')}
        for case in args.cases:
            source,route,clients,body,expected,content_type=cases[case]
            for engine in args.engines:
                for allocator in allocators:
                    name=f"{case}-{engine}-{allocator['name']}";trial=out/name;trial.mkdir()
                    server=client=None
                    with tempfile.TemporaryDirectory(prefix='offscript-alloc-') as temp:
                        prefix=temp+'/ctl'
                        library=str(args.mimalloc_stats.resolve()) if args.mimalloc_stats and allocator['name']=='mimalloc3' else allocator.get('library','')
                        preload=':'.join(x for x in [library,str(probe)] if x)
                        command=g.pin('2,3',['env','-u','MALLOC_CONF','LD_PRELOAD='+preload,'OFFSCRIPT_ALLOCATOR_PROBE_PREFIX='+prefix]+
                                      [k+'='+str(v) for k,v in allocator.get('env',{}).items()]+
                                      [str(binary),'--engine',engine,'--workers','2','--max-requests','512','--memory-details']+
                                      (['--isolate-compilation','--gc-heap-mib','2'] if engine=='wasm' else ['--quickjs-native-json'])+[str(sources[source])])
                        try:
                            server=g.common.Server(command,trial,'server');pid=server.process.pid
                            def snap(label):
                                os_before=g.common.process_metrics(pid)
                                native=native_stats(prefix,pid)
                                memory=g.common.memory.snapshot(pid,server.base,binary)
                                assert memory['available']
                                return {'label':label,'time':time.monotonic(),'process_before_stats':os_before,
                                        'native':native,'memory':memory,'process_after_stats':g.common.process_metrics(pid)}
                            (trial/'expected').write_bytes(expected)
                            if body is not None:(trial/'body').write_bytes(body)
                            config=trial/'client.json';config.write_text(json.dumps({'clients':clients,'url':server.base+route,
                                'expected':str(trial/'expected'),'body':str(trial/'body') if body is not None else None,'content_type':content_type}))
                            client=idle.BurstClient(client_binary,config,trial)
                            startup=snap('startup')
                            client.process.stdin.write(json.dumps({'command':'burst','seconds':5})+'\n');client.process.stdin.flush()
                            time.sleep(2)
                            loaded=snap('loaded')
                            load=client.read();idle.drain(server)
                            drained=snap('drained');start=time.monotonic()
                            time.sleep(3);idle3=snap('idle3')
                            time.sleep(max(0,args.idle_tail-(time.monotonic()-start)));idle_tail=snap('idle_tail')
                            inodes=idle.connection_inodes(client.process.pid,int(server.base.rsplit(':',1)[1]));assert len(inodes)==clients
                            resume=client.command('probe')
                            client.close();client=None;idle.drain(server);time.sleep(2)
                            closed=snap('connections_closed')
                            for snapshot in [drained,idle3,idle_tail,closed]:
                                assert not any(snapshot['memory']['after']['metrics'][f] for f in idle.FIELDS)
                            row={'case':case,'engine':engine,'allocator':allocator['name'],'command':command,
                                 'library_sha256':g.common.digest(Path(library)) if library else None,'startup':server.startup,
                                 'load':load,'resume':resume,'snapshots':[startup,loaded,drained,idle3,idle_tail,closed]}
                            report['runs'].append(row);save()
                            print(name,'RSS MiB load/idle3/idle-tail/closed',*[round(s['process_before_stats']['rss_kib']/1024,2) for s in [loaded,idle3,idle_tail,closed]],flush=True)
                        finally:
                            if client:client.close()
                            if server:server.close()
        report['complete']=True
    finally:
        for upstream in upstreams:upstream.close()
        save()


if __name__=='__main__':main()
