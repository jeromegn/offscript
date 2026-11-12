function StackCtor(fail) { this.self = arguments.callee; if (fail) throw new Error('construct stack'); }
function stackNew(C, fail) { return new C(fail); }
for (var i = 0; i < 12000; i++) stackNew(StackCtor, false);
try { stackNew(StackCtor, true); } catch (e) {
  console.log(e.stack.split('\n').slice(1, 3).map(function (s) {
    var m = /\b(StackCtor|stackNew) \(.*:(\d+):(\d+)\)/.exec(s);
    return m ? m[1] + '@' + m[2] + ':' + m[3] : 'missing';
  }).join(' '));
}
