"""Write linked Browser fixtures for the interp_props probe."""
import argparse
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('directory', type=Path)
parser.add_argument('--heap', action='store_true', help='retain 1024 independent receivers across a full GC')
parser.add_argument('--iterations', type=int, default=8192)
options = parser.parse_args()
options.directory.mkdir(parents=True, exist_ok=True)
if options.heap:
    for arity in (0, 2, 8):
        actuals = ','.join(['1'] * arity)
        for kind in ('plain', 'formal', 'alias'):
            formals = '' if kind == 'plain' else 'a,b'
            write = 'a=2;' if kind == 'alias' else ''
            for strict in ('strict', 'sloppy'):
                prefix = '"use strict";' if strict == 'strict' else ''
                for value in ('arguments', 'control'):
                    result = 'null' if value == 'control' else 'arguments'
                    stem = options.directory / f'{arity}-{kind}-{strict}-{value}'
                    stem.with_suffix('.src').write_text(
                        f'var keep=new Array(1024);function retained({formals}){{{prefix}{write}return {result}}}'
                        f'function fill(n){{for(var j=0;j<n;j++)keep[j]=retained({actuals})}}')
                    stem.with_suffix('.warm').write_text('fill(1024);keep.fill(null);')
                    stem.with_suffix('.driver').write_text('fill(1024);void 0;')
    raise SystemExit

rows = {
    'control': ('', 'return 1'),
    'parameter': ('a,b', 'return b'),
    'length': ('', 'return arguments.length'),
    'index': ('', 'return arguments[1]'),
    'variable-index': ('', 'return arguments[one]'),
    'formal-length': ('a,b', 'return arguments.length'),
    'formal-index': ('a,b', 'return arguments[1]'),
    'formal-variable-index': ('a,b', 'return arguments[one]'),
    'parameter-key': ('a,b', 'return arguments[a]'),
    'parameter-key-control': ('a,b', 'return b'),
    'literal': ('a,b', 'return [a,b]'),
    'lookups': ('a,b', 'const m=Array.prototype.slice, c=m.call; return [a,b]'),
    'guarded': ('', '''const current=Array.prototype.slice, invoke=current.call;
        if(current===slice && invoke===call) return [arguments[0],arguments[1]];
        return Reflect.apply(invoke,current,[arguments])'''),
    'copy': ('', 'var v=[]; for(var j=0;j<arguments.length;j++) v[j]=arguments[j]; return v'),
    'slice': ('', 'return Array.prototype.slice.call(arguments)'),
    'slice-start': ('', 'return Array.prototype.slice.call(arguments,1)'),
    'literal-slice': ('', 'return [].slice.call(arguments,1)'),
    'from': ('', 'return Array.from(arguments)'),
    'spread': ('', 'return [...arguments]'),
    'call': ('a,b', 'return target.call(this,a,b)'),
    'apply-this': ('', 'return target.apply(this,arguments)'),
    'apply-null': ('', 'return target.apply(null,arguments)'),
    'concat': ('', 'return Array.prototype.concat.apply([],arguments)'),
    'pass': ('', 'return read(arguments)'),
    'escape': ('', 'return arguments'),
    'mapped': ('a,b', 'b=7; return arguments[1]'),
}
for strict in ('sloppy', 'strict'):
    for arity in (0, 2, 8):
        args = ','.join(["'getText'", 'i', '2', '3', '4', '5', '6', '7'][:arity])
        for name, (formals, body) in rows.items():
            if arity != 2 and name not in ('control', 'slice', 'guarded', 'escape'):
                continue
            prefix = '"use strict";' if strict == 'strict' else ''
            operands = '1,i' if name.startswith('parameter-key') else args
            extra = ",one=1" if "variable-index" in name else ""
            src = f"""const slice=Array.prototype.slice,call=Function.prototype.call{extra};
var sink; function target(a,b){{return b}} function read(v){{return v[1]}}
function measured({formals}){{{prefix}{body}}}
function run(n){{for(let i=0;i<n;i++) sink=measured({operands})}}"""
            stem = options.directory / f'{strict}-{arity}-{name}'
            stem.with_suffix('.src').write_text(src)
            stem.with_suffix('.warm').write_text('run(40);')
            stem.with_suffix('.driver').write_text(f'run({options.iterations});')
