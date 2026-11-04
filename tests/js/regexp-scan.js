// The engine's start-position scans (docs/regexp-engine.md): a single unit,
// a literal of two or more units and a set of units, at every alignment,
// around units of 256 and more and around the ends of the input. The output
// matches Node.
function show() { var p = []; for (var i = 0; i < arguments.length; i++) p.push(JSON.stringify(arguments[i])); console.log(p.join(' ')); }
var all = ''; for (var c = 0; c < 600; c++) all += String.fromCharCode(c);
for (var k = 0; k < 300; k += 7) {
  var hay = all.slice(k) + all.slice(0, k);
  show(k, hay.search(/[\s]/), hay.search(/[\x80-\xff]/), hay.search(/[^\x00-\x7f]/), hay.search(/[a-cā]/), hay.search(/Ő/), hay.search(/xy/), hay.search(/\x7f\x80/), hay.search(/[ÿĀ]/));
}
var long = 'ab'.repeat(40) + 'abc' + 'x'.repeat(17) + 'é' + 'y'.repeat(30) + 'Ā' + 'z'.repeat(9);
for (var start = 0; start < long.length; start += 5) {
  var g = /[éĀc]/g; g.lastIndex = start; var r = g.exec(long);
  var h = /bc|yĀ|zz/g; h.lastIndex = start; var q = h.exec(long);
  show(start, r && r.index, q && q.index);
}
var csv = ('abcdefghijklmnopqrstuvwxyz0123456789'.repeat(3) + ',').repeat(50);
var count = 0; var re = /[",\n]/g; while (re.exec(csv)) count++;
show(count, csv.replace(/</g, '&lt;').length, csv.split(/9a/).length, csv.search(/z0,a/), csv.lastIndexOf('9,'));
