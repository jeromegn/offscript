function check(actual, expected) {
  if (actual !== expected) throw new Error('string width mismatch: ' + actual + ' != ' + expected);
}
const literals = ['', 'a', 'aaa', 'aaaa', 'aaaaa', 'aaaaaaaa',
  'éaaa', 'aaaé', 'aaaaé', 'aaaaaaaé', 'aaaaaaaaaaaaaaaé',
  'Āaaa', 'aaaĀ', 'aaaaĀ', 'aaaaaaaĀ', 'aaaaaaaaaaaaaaaĀ',
  '\u0000aaa', 'aaa\ud800', 'aaaa\udfff', 'aaaaaaaaaaaaaaa\uffff'];
for (let i = 0; i < literals.length; i++) {
  const text = literals[i];
  for (let j = 0; j < 2; j++) {
    const suffix = String.fromCharCode(j ? 256 : 65);
    const result = text + suffix;
    check(result.length, text.length + 1);
    for (let k = 0; k < text.length; k++) check(result.charCodeAt(k), text.charCodeAt(k));
    check(result.charCodeAt(text.length), j ? 256 : 65);
    check(result.substring(0, text.length), text);
  }
}
console.log('string literal width ok');
