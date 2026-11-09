#!/usr/bin/env python3
"""Emit fixed-work function-call drivers. Run with scripts/runtime-loop.py's precompiled runtime or prime once before perf stat."""
import argparse
from pathlib import Path


def drivers(count):
    result = {}
    for arity in range(5):
        actual = ','.join(['i', '2', '3', '4'][:arity])
        for kind, ret in [('scalar', 'a'), ('escaping', 'arguments')]:
            params = 'a,b,c,d' if kind == 'scalar' else 'a,b,c,d,e'
            # Array lookup prevents guarded direct named-call specialization.
            result[f'{kind}{arity}'] = (
                f'function f({params}) {{ return {ret}; }}\n'
                f'var fs=[f,f], v; for(var i=0;i<{count};i++) v=fs[i&1]({actual});\n'
                'print(typeof v);\n')
    result['numeric-return'] = (
        'function f(a){return a;}\n'
        f'function run(){{var v=0;for(var i=0;i<{count};i++) v+=f(i);return v;}}\n'
        'print(run());\n')
    for arity in range(5):
        params = ','.join(['a', 'b', 'c', 'd'][:arity])
        actual = ','.join(['i', '2', '3', '4'][:arity])
        ret = 'stored' if arity == 0 else 'a'
        result[f'numeric-return{arity}'] = (
            f'var stored=1;function f({params}){{return {ret};}}\n'
            f'function run(){{var v=0;for(var i=0;i<{count};i++)v+=f({actual});return v;}}\n'
            'print(run());\n')
    for name in ['method', 'construct', 'class']:
        source = ('function P(x){this.x=x;} P.prototype.get=function(){return this.x;};'
                  'var p=new P(1);')
        if name == 'class':
            source = 'class P { x; constructor(x){this.x=x;} }'
        statement = 'v=p.get();' if name == 'method' else 'v=new P(i);'
        result[name] = source + f'var v;for(var i=0;i<{count // 2};i++){{{statement}}}print(typeof v);\n'
    for bound_count in range(5):
        for call_count in [0, 1, 4]:
            bound = ','.join(str(i + 10) for i in range(bound_count))
            actual = ','.join(['i', '2', '3', '4'][:call_count])
            for kind, returned in [('bound', 'a'), ('bound-escaping', 'arguments')]:
                result[f'{kind}{bound_count}-{call_count}'] = (
                    f'function f(a,b,c,d,e){{return {returned};}}\n'
                    f'var fns=[f.bind(null{"," if bound else ""}{bound})],v;\n'
                    f'for(var i=0;i<{count};i++)v=fns[0]({actual});\n'
                    'print(typeof v);\n')
    result['retained-closures'] = '''var held = [];
function make(i) {
  var payload = new Uint8Array(65536);
  payload[0] = i & 255;
  function strictRetainer(value) {
    'use strict';
    if (payload[0] !== (i & 255)) throw new Error('capture');
    return arguments;
  }
  return strictRetainer(i);
}
for (var i = 0; i < 256; i++) held.push(make(i));
JAWSM.collectGarbage();
print(held.length, held[0][0], held[255][0]);
'''
    for arity in [0, 1, 4, 8, 32]:
        actual = ','.join(str(i + 1) for i in range(arity))
        result[f'call-wide{arity}'] = (
            'function f(a){return a;}var v;\n'
            f'for(var i=0;i<{count};i++)v=f.call(null{"," if actual else ""}{actual});\n'
            'print(typeof v);\n')
        for kind, returned in [('apply', 'a'), ('apply-escaping', 'arguments')]:
            result[f'{kind}{arity}'] = (
                f'function f(a){{return {returned};}}var args=[{actual}],v;\n'
                f'for(var i=0;i<{count};i++)v=f.apply(null,args);\n'
                'print(typeof v);\n')
    for name, setup, operation in [
        ('native-args1', 'var p={},v;Object.defineProperty(p,"x",{set:function(a){v=a;}});', 'p.x=i'),
        ('native-args2', 'var p=new Proxy({},{has:function(t,k){return true;}}),v;', 'v="x" in p'),
        ('native-args3', 'var p=new Proxy({},{get:function(t,k,r){return 1;}}),v;', 'v=p.x'),
        ('native-args4', 'var p=new Proxy({},{set:function(t,k,v,r){return true;}}),v;', 'p.x=i'),
    ]:
        result[name] = setup + f'for(var i=0;i<{count};i++){{{operation};}}print(typeof v);\n'
    for arity in [0, 1, 4]:
        actual = ','.join(str(i + 1) for i in range(arity))
        # PLAIN does not imply a scalar body: reading formal five requires
        # the generic JSArgs entry even for a narrow apply list.
        result[f'apply-wide-body{arity}'] = (
            'function f(a,b,c,d,e){return e;}\n'
            'if(f.apply(null,[1,2,3,4,5])!==5)throw new Error("wide apply");\n'
            f'var args=[{actual}],v;for(var i=0;i<{count};i++)v=f.apply(null,args);\n'
            'if(v!==undefined)throw new Error("missing formal");print(typeof v);\n')
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--out', type=Path, required=True)
    parser.add_argument('--iterations', type=int, default=200000)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    for name, source in drivers(args.iterations).items():
        (args.out / (name + '.js')).write_text(source)


if __name__ == '__main__':
    main()
