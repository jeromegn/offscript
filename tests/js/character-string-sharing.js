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

// Short pooled views used as interned property names must retain their own
// unit and ordering through shape growth and dictionary materialization.
const keyed = {};
for (let code = 0; code < 256; code++) keyed[characters[code]] = code;
for (let code = 0; code < 256; code++) check(keyed[String.fromCharCode(code)], code);
check(Object.keys(keyed).length, 256);
const ordered = {};
ordered[characters[65]] = 1;
ordered[characters[233]] = 2;
ordered[String.fromCharCode(256)] = 3;
check(Object.keys(ordered).join(','), 'A,é,Ā');
delete ordered[characters[65]];
ordered[characters[65]] = 4;
check(Object.keys(ordered).join(','), 'é,Ā,A');
check(ordered[characters[233]], 2);

// Byte encoders must honor the pooled view's offset and produce independent
// writable storage, including characters at both ends of the shared backing.
if (typeof TextEncoder === 'function') {
  const encoder = new TextEncoder();
  for (const code of [0, 65, 127, 128, 233, 255]) {
    const encoded = encoder.encode(characters[code]);
    check(encoded.length, code < 128 ? 1 : 2);
    check(encoded[0], code < 128 ? code : 192 | (code >> 6));
    if (code >= 128) check(encoded[1], 128 | (code & 63));
    encoded[0] = 42;
    check(characters[code].charCodeAt(0), code);
    check(String.fromCharCode(code).charCodeAt(0), code);
  }
}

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
