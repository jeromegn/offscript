var allocationSize = 1;
async function* unstarted(bytes) { throw new Error('body ran'); yield bytes.length; }
var returned = [], thrown = [];
for (var i = 0; i < 64; i++) {
  var a = unstarted(new Uint8Array(allocationSize)); returned.push(a); a.return();
  var b = unstarted(new Uint8Array(allocationSize)); thrown.push(b); b.throw(3).catch(function (e) { if (e !== 3) throw e; });
}
print('unstarted memory');
