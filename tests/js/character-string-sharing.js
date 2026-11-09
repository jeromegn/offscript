function check(actual, expected) {
  if (actual !== expected) throw new Error('character string: ' + actual + ' != ' + expected);
}

// Exercise every cached unit through creation, slicing and indexed access.
// Retain earlier results while concatenation transfers other strings' spare
// capacity; a shared character must never become an append owner.
const characters = [];
for (let code = 0; code < 256; code++) characters.push(String.fromCharCode(code));
for (let pass = 0; pass < 3; pass++) {
  for (let code = 0; code < 256; code++) {
    const character = characters[code];
    const source = 'prefix' + character + 'suffix';
    check(String.fromCharCode(code), character);
    check(String.fromCodePoint(code), character);
    check(source.charAt(6), character);
    check(source[6], character);
    check(source.slice(6, 7), character);
    check(Object.getOwnPropertyDescriptor(Object(source), '6').value, character);
    check(JSON.parse(JSON.stringify(character)), character);
    check((character + 'x').charCodeAt(0), code);
    check((character + 'y').charCodeAt(1), 121);
    check(character.length, 1);
    check(character.charCodeAt(0), code);
  }
}

// Primitive sharing must not share mutable String wrapper objects.
const first = Object(characters[65]), second = Object(characters[65]);
first.extra = 7;
check(first === second, false);
check(second.extra, undefined);
check(first.valueOf(), 'A');
check(Object.getOwnPropertyDescriptor(first, '0').writable, false);
check(Object.keys(first).join(','), '0,extra');

// Uncached UTF-16, lone surrogates and coercion keep the general behavior.
for (const code of [256, 1024, 55296, 56320, 65535]) {
  const character = String.fromCharCode(code);
  check(character.length, 1);
  check(character.charCodeAt(0), code);
  check(('x' + character + 'y').slice(1, 2), character);
  check(JSON.parse(JSON.stringify(character)), character);
}
check(String.fromCharCode(-1).charCodeAt(0), 65535);
check(String.fromCharCode(65536), characters[0]);
check(String.fromCharCode({valueOf() { return 233; }}), characters[233]);
check(''.charAt(0), '');
check('x'.charAt(1), '');
console.log('character string sharing ok');
