function check(actual, expected, description) {
  if (actual !== expected) throw new Error(description + ': ' + actual);
}

let declarations = '';
for (let i = 0; i < 512; i++) {
  declarations += (i % 2 ? 'const' : 'let') + 'binding' + i + ' = ' + i + ';\n';
}
let makeScope = eval(`(function (offset) {
  try {
    eval('binding511');
    throw new Error('missing TDZ');
  } catch (error) {
    if (!(error instanceof ReferenceError)) throw error;
  }
  ${declarations}
  function capture() { return binding0 + binding511 + offset; }
  check(eval('{ let binding511 = 8; eval("binding511") }'), 8, 'shadowing');
  eval('var removable = 3; var survivor = 5;');
  check(eval('removable + survivor'), 8, 'insert');
  check(eval('delete removable'), true, 'delete early slot');
  check(eval('typeof removable'), 'undefined', 'deleted name');
  check(eval('survivor'), 5, 'shifted slot');
  eval('var removable = 10;');
  check(eval('removable + survivor'), 15, 'reinsert');
  return capture;
})`);
let first = makeScope(2);
let second = makeScope(7);
check(first(), 513, 'first captured scope');
check(second(), 518, 'second captured scope');
check(first(), 513, 'revisited scope');
