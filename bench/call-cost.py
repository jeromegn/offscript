"""Generate linked plain-call workloads for bench/probes/interp_props.rs."""
import argparse
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('directory', type=Path)
parser.add_argument('--iterations', type=int, default=8192)
opts = parser.parse_args()
opts.directory.mkdir(parents=True, exist_ok=True)

declarations = """
var sink;
function trivial(x){return x}
"""
rows = {
    'empty': ('', ''),
    'store': ('', 'sink=i;'),
    'declare': ('', 'sink=trivial(i);'),
    'const-expr': ('const fun=function(x){return x};', 'sink=fun(i);'),
    'const-arrow': ('const fun=x=>x;', 'sink=fun(i);'),
    'capture': ('', 'sink=fun(i);'),
    'callback': ('', 'sink=fun(i);'),
    'own': ('var obj={m:trivial};', 'sink=obj.m(i);'),
    'proto': ('var obj=Object.create({m:trivial});', 'sink=obj.m(i);'),
    'zero': ('function zero(){return 0}', 'sink=zero();'),
    'three': ('function third(x,y,z){return z}', 'sink=third(i,i,i);'),
    'six': ('function sixth(a,b,c,d,e,f){return f}', 'sink=sixth(i,i,i,i,i,i);'),
    'consecutive-three': ('function third(a,b,c){return c}', 'sink=third(a,b,c);'),
    'consecutive-six': ('function sixth(a,b,c,d,e,f){return f}', 'sink=sixth(a,b,c,d,e,f);'),
    'arithmetic': ('function plus(x){return x+1}', 'sink=plus(i);'),
    'nested-plain': ('function plus(x){return 1+trivial(x)}', 'sink=plus(i);'),
    'few': ('function third(x,y,z){return z}', 'sink=third(i);'),
    'extra': ('', 'sink=trivial(i,i,i);'),
    'this': ('var obj={m:function(x){return this}};', 'sink=obj.m(i);'),
    'rest': ('function tail(x,...xs){return xs.length}', 'sink=tail(i,i,i);'),
    'default-hit': ('function def(x=7){return x}', 'sink=def(i);'),
    'default-used': ('function def(x=7){return x}', 'sink=def();'),
    'discard': ('', 'trivial(i);'),
    'local-control': ('','last=i;'),
    'local-declare': ('','last=trivial(i);'),
    'local-const': ('const fun=function(x){return x};','last=fun(i);'),
    'local-callback': ('','last=fun(i);'),
    'local-own': ('var obj={m:trivial};','last=obj.m(i);'),
    'local-proto': ('var obj=Object.create({m:trivial});','last=obj.m(i);'),
    'top-unit': ('','sink=trivial(i);'),
    'top-empty': ('',''),
    'top-store': ('','sink=i;'),
    'top-declare': ('','sink=trivial(i);'),
}
for name,(setup,op) in rows.items():
    p=opts.directory/name
    loop='for(var i=0;i<n;i++){'+op+'}'
    driver=f'gMeasured({opts.iterations}, trivial);'
    warm='gMeasured(40,trivial);'
    if name.startswith('top-'):
        # Measure actual top-level script bytecode, including its global counter.
        source='var n=0,i=0,sink;function trivial(x){return x}'
        warm='n=40;'
        driver=('function trivial(x){return x}' if name=='top-unit' else '')+f'n={opts.iterations};'+loop
        p.with_suffix('.top').write_text('')
    else:
        if name.startswith('local-'):
            loop='var last;'+loop+'sink=last;'
        formals = ',fun' if name in ('callback','local-callback') else ''
        if name.startswith('consecutive-'):
            formals = ',a,b,c' if name == 'consecutive-three' else ',a,b,c,d,e,f'
            actuals = ',1,2,3' if name == 'consecutive-three' else ',1,2,3,4,5,6'
            driver = f'gMeasured({opts.iterations}{actuals});'
            warm = f'gMeasured(40{actuals});'
        body='function gMeasured(n'+formals+'){'+loop+'}'
        if name=='capture':
            body='var gMeasured=(function(fun){return '+body+'})(trivial);'
        source=declarations+setup+body
    p.with_suffix('.src').write_text(source)
    p.with_suffix('.driver').write_text(driver)
    p.with_suffix('.warm').write_text(warm)
