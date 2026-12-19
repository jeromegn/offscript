// Exercise short joins with a mix of literal and flat views. A byte view may
// start inside a larger array, including a pooled one-character string.
function check(actual, expected) {
  if (actual !== expected) throw new Error(JSON.stringify([actual, expected]));
}

function pair(label) { return '</' + label + '>'; }
function wrapped(label) { return 'préfix-' + label + '-end'; }
function wide(label) { return 'head-' + label + '-Ω'; }
function three(label, tail) { return 'é:' + label + tail; }
function four(a, b, c) { return a + ':' + b + c; }
function five(a, b, c, d) { return a + '|' + b + c + d; }
function view(s) { return ('xx' + s + 'yy').slice(2, -2); }
const bytes = new TextEncoder();
function verify(s, parts) {
  const expected = parts.join('');
  check(s, expected);
  check(bytes.encode(s).join(','), bytes.encode(expected).join(','));
}

for (const part of ['x', 'red', 'café', '\u0000', 'Ω', '\ud800', '\udc00', '', 'y'.repeat(80)]) {
  const text = view(part);
  verify(wrapped(text), ['préfix-', part, '-end']);
  verify(wide(text), ['head-', part, '-Ω']);
  verify(pair(part), ['</', part, '>']);
  verify(pair(text), ['</', part, '>']);
  verify(three(text, view('à')), ['é:', part, 'à']);
  verify(three('p', text), ['é:', 'p', part]);
  verify(four(view('left'), text, 'end'), ['left', ':', part, 'end']);
  verify(four('left', 'm', text), ['left', ':', 'm', part]);
  verify(five(view('ab'), 'cd', text, '!'), ['ab', '|', 'cd', part, '!']);
  verify(five('ab', 'cd', 'e', text), ['ab', '|', 'cd', 'e', part]);
}

// The last character can change the representation and take a join
// across the size limit. Mutating the result must leave every alias intact.
for (const n of [1, 2, 7, 8, 9, 29, 53, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65]) {
  const prefix = 'z'.repeat(n);
  const label = view(prefix);
  const x = five(label, 'q', 'wx', '!');
  const y = four(x, 't', 'é');
  const z = four(x, 's', '☃');
  verify(x, [prefix, '|qwx!']);
  verify(y, [prefix, '|qwx!:té']);
  verify(z, [prefix, '|qwx!:s☃']);
  verify(pair(label), ['</', prefix, '>']);
  check(label, prefix);
}

for (const n of [1, 2, 3, 4, 7, 8, 15, 16, 30, 51, 52, 53, 63, 64, 1000]) {
  const text = view('A'.repeat(n));
  const result = wrapped(text);
  verify(result + '!', ['préfix-', text, '-end!']);
  check(result, 'préfix-' + text + '-end');
}

// Bailout may run user code which itself appends into the same prefix.
const base = pair('x');
let seen = '';
let branch;
const observable = {
  [Symbol.toPrimitive](hint) {
    seen += hint;
    branch = base + '~';
    return 'Ω';
  }
};
check(five(base, 'i', 'x', observable), '</x>|ixΩ');
check(base, '</x>');
check(branch, '</x>~');
check(seen, 'default');
let caught;
try { four(base, 'q', Symbol()); } catch (error) { caught = error; }
check(caught instanceof TypeError, true);
check(base, '</x>');
console.log('flat joins ok');
