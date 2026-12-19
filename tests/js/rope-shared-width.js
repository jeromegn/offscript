// The two parents share a subtree. Accessing a middle character of the
// wide parent flattens it before the other parent is traversed.
function join(a, b) { return a + b; }
const encoder = new TextEncoder();
function check(c) {
  const shared = join(c.repeat(75), 'b'.repeat(64));
  const narrow = join(shared, shared);
  const wide = join(shared, '🙂' + 'B'.repeat(75));
  if (wide.charCodeAt(45) !== c.charCodeAt(0)) throw Error('wide parent');
  const bytes = encoder.encode(narrow);
  const expected = (c === 'a' ? 75 : 150) + 64;
  if (bytes.length !== expected * 2 || bytes[expected - 1] !== 98
      || bytes[expected] !== (c === 'a' ? 97 : 195)) throw Error('shared leaf');
  if (narrow.charCodeAt(139) !== c.charCodeAt(0)) throw Error('flattened value');
}
check('a');
check('é');
