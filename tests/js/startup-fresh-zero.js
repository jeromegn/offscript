function check(value) { if (!value) throw new Error('fresh zero'); }
var bytes = new Uint8Array(new ArrayBuffer(200000));
for (var i = 0; i < bytes.length; i += 4096) check(bytes[i] === 0);
for (var i = 0; i < 1000; i++) {
  var object = i % 2 ? { x: i, y: 2 } : { y: 3, x: i };
  check(object.x === i);
  object.x++;
  check(object.x === i + 1);
  bytes[i] = i & 255;
}
for (var i = 0; i < 1000; i++) check(bytes[i] === (i & 255));
console.log('fresh zero ok');
