#!/usr/bin/env python3
"""Write two reproductions from Octane's code-load.js (fetched by `scripts/bench.py fetch octane-code-load`):

  code-load-order-a.js   eval the Closure Library base.js, then jQuery 1.7.2, as code-load does.
                         At 3662c9d (and any build before agent/relocatable-units) the second eval
                         fails with "dynamic compilation failed: name out of bounds"
                         (src/dynamic.rs link_names); trunk 4c95a3f8 passes.
  code-load-order-b.js   the same two evals in the other order. Trunk 4c95a3f8 still fails with
                         "Dynamic compilation of this source is not supported", the guard for
                         names that a map interned locally (docs/runtime-split.md, "Canonical
                         names"). QuickJS and V8 accept both orders.

Usage: bench/repros/make-code-load-repro.py OUTPUT_DIRECTORY
Then:  ferroscript run OUTPUT_DIRECTORY/code-load-order-a.js
"""
import json
import re
import subprocess
import sys
from pathlib import Path

root = Path(__file__).resolve().parents[2]
source = root / 'target/bench/src/octane-code-load/code-load.js'
if not source.exists():
    subprocess.run([str(root / 'scripts/bench.py'), 'fetch', 'octane-code-load'], check=True)
text = source.read_text()


def literal(name):
    """The value of `var NAME = "...\\<newline>..."` in code-load.js, unescaped."""
    match = re.search(r'^var %s = ("(?:[^"\\]|\\.|\\\n)*")' % name, text, re.M | re.S)
    return json.loads(match.group(1).replace('\\\n', ''))


mock = ("function MockElement() { this.appendChild = function (a) {}; this.createComment = function (a) {};"
        " this.createDocumentFragment = function () { return new MockElement(); };"
        " this.createElement = function (a) { return new MockElement(); }; this.documentElement = this;"
        " this.getElementById = function (a) { return 0; }; this.getElementsByTagName = function (a) { return [0]; };"
        " this.insertBefore = function (a, b) {}; this.removeChild = function (a) {}; this.setAttribute = function (a, b) {}; }\n")
closure = "var googsalt=1;" + literal('BASE_JS') + "(function(){return goog.cloneObject(googsalt);})();"
jquery = ("var windowmock = {'document':new MockElement(),'location':{'href':''},'navigator':{'userAgent':''}};"
          "var jQuerySalt=1;" + literal('JQUERY_JS') +
          "(function(){return windowmock.jQuery.grep([jQuerySalt],function(a,b){return true;})[0];})();")
out = Path(sys.argv[1])
out.mkdir(parents=True, exist_ok=True)
for name, first, second in (('a', closure, jquery), ('b', jquery, closure)):
    (out / f'code-load-order-{name}.js').write_text(
        mock + f'var first = (0, eval)({json.dumps(first)});\nvar second = (0, eval)({json.dumps(second)});\n'
        "if (first !== 1 || second !== 1) throw new Error('wrong results ' + first + ' ' + second);\nprint('ok');\n")
print(f'wrote {out}/code-load-order-a.js and code-load-order-b.js')
