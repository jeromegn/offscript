// Cross-checks the compiled runtime's String.prototype.normalize against the
// crate: FNV-1a over the UTF-16 units of the four forms of every code point
// (unpaired surrogates included), alone and in three contexts, in the order
// of `exhaustive_checksum` in tests.rs. It takes about 40 seconds:
//
//   scripts/cargo.sh test --offline --release --manifest-path crates/normalizer/Cargo.toml \
//     exhaustive_checksum -- --ignored --nocapture      # prints "hash bf2655fa"
//   target/test262/ferroscript run crates/normalizer/checksum.js    # prints "hash bf2655fa"
var h = 0x811c9dc5 | 0;
function mix(units) {
  for (var i = 0; i < units.length; i++) {
    h = Math.imul(h ^ units.charCodeAt(i), 16777619);
  }
  h = Math.imul(h ^ 0xffff, 16777619);
}
var forms = ['NFC', 'NFD', 'NFKC', 'NFKD'];
function each(s) {
  for (var f = 0; f < 4; f++) {
    mix(s.normalize(forms[f]));
  }
}
for (var cp = 0; cp <= 0x10ffff; cp++) {
  var s;
  if (cp >= 0x10000) { var v = cp - 0x10000; s = String.fromCharCode(0xd800 + (v >> 10), 0xdc00 + (v & 1023)); }
  else s = String.fromCharCode(cp);
  each(s);
  each('a' + s);
  each(s + '́');
  each('xy' + s + '̣z');
}
print('hash ' + (h >>> 0).toString(16));
