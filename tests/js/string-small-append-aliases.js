function check(actual, expected) {
  if (actual !== expected) throw new Error('append alias mismatch: ' + actual + ' != ' + expected);
}
for (const code of [65, 233, 256, 55296]) {
  const unit = String.fromCharCode(code);
  let text = unit;
  const prefixes = [text];
  for (let i = 1; i < 80; i++) {
    text += unit;
    prefixes.push(text);
  }
  for (let i = 0; i < prefixes.length; i++) {
    const prefix = prefixes[i];
    check(prefix, unit.repeat(i + 1));
    check(prefix.length, i + 1);
    const left = prefix + 'x', right = prefix + 'y';
    check(left.charCodeAt(i + 1), 120);
    check(right.charCodeAt(i + 1), 121);
    check(prefix, prefixes[i]);
    check(prefix.slice(1), unit.repeat(i));
    check((prefix + prefix).length, (i + 1) * 2);
  }
}
// A wide append must preserve the narrow prefix, including its spare units.
let narrow = 'a' + String.fromCharCode(98);
const saved = narrow, wide = narrow + '\u0100', latin = narrow + 'é';
narrow += 'c';
check(saved, 'ab');
check(wide, 'ab\u0100');
check(latin, 'abé');
check(narrow, 'abc');
check(JSON.stringify([saved, narrow, wide, latin]), '["ab","abc","abĀ","abé"]');
check(/^ab$/.test(saved), true);
check(/\u0000/.test(saved), false);
check(saved.replace(/$/, '!'), 'ab!');
check(saved.match(/./g).join(','), 'a,b');
check(saved.toUpperCase(), 'AB');
if (typeof TextEncoder === 'function') {
  check(new TextEncoder().encode(saved).length, 2);
  check(new TextEncoder().encode('\ud800' + String.fromCharCode(120)).length, 4);
}
console.log('small append aliases ok');
