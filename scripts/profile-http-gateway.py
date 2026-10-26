#!/usr/bin/env python3
"""Sample the complete asynchronous gateway over TCP, excluding compilation/warmup."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location('gateway', ROOT/'scripts/bench-http-gateway.py')
gateway = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gateway)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--server', type=Path, default=ROOT/'target/release/ferroscript-http')
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--oha', default=shutil.which('oha'))
    parser.add_argument('--deno', default=shutil.which('deno'))
    parser.add_argument('--clients', type=int, default=128)
    parser.add_argument('--heap-mib', type=int, default=2)
    parser.add_argument('--delay-ms', type=int, default=5)
    parser.add_argument('--seconds', type=int, default=10)
    args = parser.parse_args()
    if not args.oha or not args.deno or min(args.clients,args.heap_mib,args.seconds)<=0:
        parser.error('oha, Deno and positive settings required')
    out=args.output.resolve();out.mkdir(parents=True,exist_ok=True)
    if (out/'perf.data').exists(): parser.error('choose a fresh output directory')
    upstream=gateway.common.Server(gateway.pin('4,5',[args.deno,'run','--quiet','--no-config',
        '--no-prompt','--allow-net=127.0.0.1',str(ROOT/'examples/http/gateway-upstream.js')]),out,'upstream')
    process=None;control_read,control_write=os.pipe()
    try:
        source=out/'gateway.js'
        source.write_text('var GATEWAY_UPSTREAM='+json.dumps(upstream.base+'/')+';\n'+(ROOT/'examples/http/gateway.js').read_text())
        command=['perf','record','-e','cycles:u','-F','499','--user-callchains','-g','--call-graph','fp',
            '--delay=-1','--control',f'fd:{control_read}','-o',str(out/'perf.data'),'--']+gateway.pin('2,3',[
            str(args.server.resolve()),'--workers','2','--max-requests','512','--isolate-compilation',
            '--gc-heap-mib',str(args.heap_mib),str(source)])
        env=dict(os.environ,FERROSCRIPT_HTTP_PROFILE='1')
        with (out/'server.stderr').open('w') as err:
            process=subprocess.Popen(command,stdout=subprocess.PIPE,stderr=err,text=True,
                env=env,pass_fds=(control_read,),start_new_session=True,cwd=ROOT)
            os.close(control_read);control_read=None
            if not select.select([process.stdout],[],[],180)[0]:raise RuntimeError('startup timed out')
            startup=json.loads(process.stdout.readline());base='http://'+startup['address']
            children=Path(f'/proc/{process.pid}/task/{process.pid}/children').read_text().split()
            assert len(children)==1,children
            server_pid=int(children[0])
            mapping=Path(f'/tmp/perf-{server_pid}.map');assert mapping.exists(),mapping
            shutil.copy2(mapping,out/mapping.name)
            before=gateway.validate(base)
            path='/aggregate?q=tea+%2B+coffee&delay='+str(args.delay_ms)
            status,body=gateway.request(base,path);assert status==200 and json.loads(body)==gateway.expected('tea + coffee')
            load=gateway.pin('6,7',[args.oha,'--no-tui','--output-format','json','--worker-threads','2',
                '--http-version','1.1','-w','-t','10s','-c',str(args.clients)])
            warm=subprocess.run(load+['-z','0.5s',base+path],capture_output=True,text=True,check=True,timeout=30)
            gateway.check_load(json.loads(warm.stdout),len(body))
            os.write(control_write,b'enable\n')
            result=subprocess.run(load+['-z',str(args.seconds)+'s',base+path],capture_output=True,text=True,check=True,timeout=args.seconds+30)
            os.write(control_write,b'disable\n')
            (out/'load.json').write_text(result.stdout)
            count=gateway.check_load(json.loads(result.stdout),len(body))
            assert gateway.validate(base)==before
            metrics=gateway.metrics(base)
            os.kill(server_pid,signal.SIGTERM)
            stdout,_=process.communicate(timeout=40);(out/'shutdown').write_text(stdout)
        for name,children in [('perf-report.txt','--no-children'),('perf-inclusive.txt','--children')]:
            result=subprocess.run(['perf','report','--stdio',children,'--call-graph','none','--sort','symbol',
                '-i',str(out/'perf.data')],capture_output=True,text=True,check=True)
            (out/name).write_text(result.stdout)
        report={'complete':True,'command':command,'startup':startup,'requests':count,'metrics':metrics,
            'settings':{k:str(v) if isinstance(v,Path) else v for k,v in vars(args).items()},
            'server_sha256':gateway.common.digest(args.server),'source_sha256':gateway.common.digest(source),
            'limitations':'profiling only, not benchmark throughput; whole server including Wasm and Rust, separate upstream excluded; frame-pointer sampling; compiler and warmup excluded'}
        (out/'report.json').write_text(json.dumps(report,indent=2)+'\n')
        print('Profile complete:',count,'validated requests',flush=True)
    finally:
        if control_read is not None:os.close(control_read)
        os.close(control_write)
        if process is not None and process.poll() is None:
            os.killpg(process.pid,signal.SIGTERM)
            try:process.communicate(timeout=10)
            except subprocess.TimeoutExpired:os.killpg(process.pid,signal.SIGKILL);process.communicate()
        upstream.close()


if __name__=='__main__':main()
