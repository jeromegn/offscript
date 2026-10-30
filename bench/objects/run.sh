#!/usr/bin/env bash
# Instructions per iteration of property operations (docs/object-model.md):
# 1,000,000 iterations minus zero, user-space instructions, 8 MiB GC heap,
# a fresh native-code cache per run. Subtract the `empty` row.
#   bench/objects/run.sh target/test262/ferroscript   [ONLY="read_own new_P"]
set -euo pipefail
BIN=$(realpath "$1")
WORK=$(mktemp -d)
cd "$WORK"
N=1000000
declare -A CASES
CASES[empty]='t = i;'
CASES[read_own]='t = o.x;'
CASES[write_own]='o.x = t;'
CASES[read_inherited]='t = o.m;'
CASES[read_poly4]='t = objs[i & 3].x;'
CASES[literal_xy]='t = {x: o, y: o};'
CASES[new_P]='t = new P(o, o);'
CASES[new_C]='t = new C();'
CASES[method_call]='t = o.m();'
for name in ${ONLY:-empty read_own write_own read_inherited read_poly4 literal_xy new_P new_C method_call}; do
  body=${CASES[$name]}
  for n in $N 0; do
    cat > case-$n.js <<JS
function P(x, y) { this.x = x; this.y = y; }
P.prototype.m = function () { return 1; };
class C { x = 1; y = 2; }
(function () {
  var o = new P(1, 2), t = null;
  var objs = [{x: 1}, {y: 1, x: 2}, {z: 1, y: 2, x: 3}, {w: 1, z: 1, y: 2, x: 3}];
  for (var i = 0; i < $n; i++) { $body }
  console.log(t === undefined ? 'u' : 'd');
})();
JS
    $BIN compile case-$n.js -o case-$n.wasm > /dev/null
  done
  a=$(FERROSCRIPT_CACHE_DIR=$(mktemp -d) perf stat -x, -e instructions:u $BIN run case-$N.wasm --gc-heap-mib 8 2>&1 >/dev/null | grep instructions | cut -d, -f1)
  b=$(FERROSCRIPT_CACHE_DIR=$(mktemp -d) perf stat -x, -e instructions:u $BIN run case-0.wasm --gc-heap-mib 8 2>&1 >/dev/null | grep instructions | cut -d, -f1)
  echo "$name $(( (a - b) / N ))"
done
