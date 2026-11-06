var evalRelease = globalThis.eval;
if (typeof evalRelease === 'function') {
  var evalReleaseClosures = [];
  var evalReleaseConstructed = [];
  for (var i = 0; i < 90; i++) {
    // A new source creates a new namespace. Keep a small subset, including
    // captures and children created after their parent has been promoted.
    var f = evalRelease('let value = ' + i + '; (function make' + i + '(x) { return function child(y) { value += y; return x + value; }; })');
    var c = f(5);
    c(1); c(1); c(1);
    if (i % 30 === 0) evalReleaseClosures.push([f, c, i]);
    var constructed = Function('value', 'return value + ' + i);
    constructed(1); constructed(1); constructed(1);
    if (i % 30 === 0) evalReleaseConstructed.push([constructed, i]);
    // A mixed setup helper's new-site cache must not pin this eval namespace.
    var mixedFactory = evalRelease('"use strict"; (function mixed' + i + '() { var Local = class {}, value = new Local; return value; })');
    mixedFactory();
    // Force a general unit miss after interpreter-only expressions too.
    evalRelease('var releaseTick = ' + i + '; releaseTick;');
  }
  for (var saved of evalReleaseClosures) {
    if (saved[1](2) !== saved[2] + 10) throw new Error('surviving closure');
    if (saved[0](10)(1) !== saved[2] + 16) throw new Error('promoted parent child');
    if (saved[0].toString().indexOf('function make' + saved[2]) !== 0) throw new Error('surviving source');
  }
  for (var savedConstructor of evalReleaseConstructed) {
    if (savedConstructor[0](2) !== savedConstructor[1] + 2) throw new Error('surviving constructor');
    if (savedConstructor[0].toString() !== 'function anonymous(value\n) {\nreturn value + ' + savedConstructor[1] + '\n}') throw new Error('surviving constructor source');
  }
  mixedFactory = null;
  evalReleaseConstructed = null; constructed = null; savedConstructor = null;
  var evalReleaseKept = evalReleaseClosures[0][1];
  evalReleaseClosures = null; f = null; c = null; saved = null;
  for (var i = 90; i < 100; i++) evalRelease('var releaseTick = ' + i + '; releaseTick;');
}
print('tier0 eval release ok');
