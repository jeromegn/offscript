#!/usr/bin/env python3
"""Fixed-work generic numeric operators; entry probe verifies the helper count."""
import argparse
from pathlib import Path


def drivers(count):
    result = {}
    for name, operation in [('ushr', 'a >>> b'), ('le', 'a <= b'),
                            ('gt', 'a > b'), ('ge', 'a >= b')]:
        cases = [('zero', '65537', '0'), ('nonzero', '65537', '1')]
        if name == 'ushr':
            cases += [('fraction', '65537.5', '0'), ('negative', '-65537', '0'),
                      ('wrapper', 'new Number(65537)', '0')]
        for case, left, right in cases:
            result[f'{name}-{case}'] = (
                f'function run(a,b){{var out;for(var i=0;i<{count};i++)out={operation};return out;}}\n'
                f'var args={{a:{left},b:{right}}};print(run(args.a,args.b));\n')
    for case, value in [('number', '65537'), ('boolean', 'true'), ('null', 'null'),
                        ('undefined', 'undefined'), ('string', "'value'"), ('object', '{}')]:
        result[f'truth-{case}'] = (
            f'function run(a){{var out;for(var i=0;i<{count};i++)out=a?1:0;return out;}}\n'
            f'var args={{a:{value}}};print(run(args.a));\n')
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
