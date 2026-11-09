#!/usr/bin/env python3
"""Fixed-work generic numeric operators; entry probe verifies the helper count."""
import argparse
from pathlib import Path


def drivers(count):
    result = {}
    for name, operation in [('add', 'a + b'), ('or', 'a | b'), ('ushr', 'a >>> b'), ('le', 'a <= b'),
                            ('gt', 'a > b'), ('ge', 'a >= b')]:
        cases = [('zero', '65537', '0'), ('nonzero', '65537', '1')]
        if name == 'add':
            cases += [('string', "'x'", '1'), ('wrapper', 'new Number(65537)', '1'),
                      ('negative-zero', '-0', '-0')]
        if name == 'ushr':
            cases += [('fraction', '65537.5', '0'), ('negative', '-65537', '0'),
                      ('wrapper', 'new Number(65537)', '0')]
        if name == 'or':
            cases += [('changed', '65536', '1'), ('negative', '-1', '65537'),
                      ('fraction', '65537.5', '1'), ('wrapper', 'new Number(65537)', '1')]
        for case, left, right in cases:
            result[f'{name}-{case}'] = (
                f'function run(a,b){{var out;for(var i=0;i<{count};i++)out={operation};return out;}}\n'
                f'var args={{a:{left},b:{right}}};print(run(args.a,args.b));\n')
    for case, operation in [('left-boxed', 'a + (i + 1)'),
                            ('right-boxed', '(i + 1) + a'),
                            ('both-boxed', 'a + (b + a)')]:
        result['pair-' + case] = (
            f'function run(a,b){{var out;for(var i=0;i<{count};i++)out={operation};return out;}}\n'
            'var args={a:65537,b:2};print(run(args.a,args.b));\n')
    for case, left, right in [('number-string', '65537', "'2'"),
                              ('string-number', "'65537'", '2'),
                              ('number-undefined', '65537', 'undefined'),
                              ('wrapper-number', 'new Number(65537)', '2'),
                              ('bigints', '65537n', '2n')]:
        result[f'numeric-{case}'] = (
            f'function run(a,b){{var out;for(var i=0;i<{count};i++)out=a-b;return out;}}\n'
            f'var args={{a:{left},b:{right}}};print(run(args.a,args.b));\n')
    for name, operation in [('int32-boxed', 'a | 0'), ('int32-unboxed', '+a | 0')]:
        for case, value in [('ordinary', '65537.5'), ('negative', '-65537.5'),
                            ('large-positive', '1e19'), ('large-negative', '-1e19'),
                            ('exponent83', '2**83 + 2**31'), ('nonfinite', 'Infinity')]:
            result[f'{name}-{case}'] = (
                f'function run(a){{var out;for(var i=0;i<{count};i++)out={operation};return out;}}\n'
                f'var args={{a:{value}}};print(run(args.a));\n')
    for case, value in [('number', '65537'), ('boolean', 'true'), ('null', 'null'),
                        ('undefined', 'undefined'), ('string', "'value'"), ('object', '{}')]:
        result[f'truth-{case}'] = (
            f'function run(a){{var out;for(var i=0;i<{count};i++)out=a?1:0;return out;}}\n'
            f'var args={{a:{value}}};print(run(args.a));\n')
    for case, left, right in [('numbers', '65537', '65537'),
                               ('strings', "'same'", "['sa','me'].join('')"),
                               ('number-string', '65537', "'65537'"),
                               ('boolean-number', 'true', '1'),
                               ('symbols', "Symbol.for('s')", "Symbol.for('s')"),
                               ('bigints', '65537n', '65537n'),
                               ('objects', '{}', '{}'), ('arrays', '[]', '[]'),
                               ('wrapper-number', 'new Number(65537)', '65537')]:
        result['eq-' + case] = (
            f'function run(a,b){{var out;for(var i=0;i<{count};i++)out=a==b;return out;}}\n'
            f'var args={{a:{left},b:{right}}};print(run(args.a,args.b));\n')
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
