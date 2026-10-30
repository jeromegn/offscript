// Sloppy-mode scripts allow legacy octal escapes in string literals (Annex B.1.2): "\034" is
// U+001C. ferroscript rejects the script at compile time: "Octal escape sequences are not
// allowed. Use the syntax '\x1c'." (octane-earley-boyer has 80 of them.)
// Expected on a correct engine: prints ok.
var s = "\034";
if (s.length !== 1 || s.charCodeAt(0) !== 28) throw new Error('"\\034" is ' + s.charCodeAt(0));
if ("\101\7\0" !== "A\x07\x00") throw new Error('octal escapes differ');
print('ok');
