// A class static block is its own var scope: its var declarations and
// assignments do not reach a same-named binding outside the block.
function check(value, label) { if (!value) throw new Error(label); }
var outer = 'outer';
var probe1, probe2;
class C {
  static { var outer = 'first block'; probe1 = outer; }
  static { var outer = 'second block'; probe2 = outer; }
}
check(outer === 'outer', 'outer binding unchanged: ' + outer);
check(probe1 === 'first block' && probe2 === 'second block', 'blocks see their own var');
var shared = 'global';
class D { static { var shared; shared = 'assigned'; } }
check(shared === 'global', 'assignment in block stays in block: ' + shared);
class E { static { var leaked = 1; } }
check(typeof leaked === 'undefined', 'declaration does not leak to global');
