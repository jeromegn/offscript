function same(actual, expected, label) { if (actual !== expected) throw Error(label + ': ' + actual); }
function sloppy(take) {
  var before = typeof block;
  if (take) {
    same(block(), 3, 'block entry initialization');
    function block() { return 3; }
  }
  return [before, typeof block, take && block()];
}
function strict() {
  'use strict';
  var saved;
  {
    same(local(), 4, 'strict block hoist');
    function local() { return 4; }
    saved = () => local();
  }
  same(typeof local, 'undefined', 'strict block privacy');
  return saved();
}
function duplicates() {
  {
    same(local(), 2, 'last declaration wins');
    function local() { return 1; }
    function local() { return 2; }
  }
  return local();
}
function parameter(local) {
  { function local() { return 9; } same(local(), 9, 'parameter block binding'); }
  return local;
}
function lexical() {
  let local = 8;
  { function local() { return 9; } same(local(), 9, 'inner lexical'); }
  return local;
}
for (var i = 0; i < 4; i++) {
  same(sloppy(false).join(','), 'undefined,undefined,false', 'untaken block');
  same(sloppy(true).join(','), 'undefined,function,3', 'annex binding');
  same(strict(), 4, 'escaped strict block function');
  same(duplicates(), 2, 'annex duplicate');
  same(lexical(), 8, 'lexical suppresses annex binding');
  same(parameter(8), 8, 'parameter suppresses annex binding');
}
print('tier0 block functions ok');
