function check(value, label) { if (!value) throw new Error(label); }
// Argument coercions that shrink a length-tracking view shorten the copy.
var rab = new ArrayBuffer(4, { maxByteLength: 8 });
var view = new Uint8Array(rab);
for (var i = 0; i < 4; i++) view[i] = i;
view.copyWithin({ valueOf: function() { rab.resize(3); return 2; } }, 0);
check(view.join(',') === '0,1,0', 'truncated forward copy: ' + view.join(','));

rab = new ArrayBuffer(4, { maxByteLength: 8 });
view = new Uint8Array(rab);
for (i = 0; i < 4; i++) view[i] = i;
view.copyWithin({ valueOf: function() { rab.resize(3); return 2; } }, 1);
check(view.join(',') === '0,1,1', 'truncated overlapping copy forward: ' + view.join(','));

rab = new ArrayBuffer(4, { maxByteLength: 8 });
view = new Uint8Array(rab);
for (i = 0; i < 4; i++) view[i] = i;
view.copyWithin(0, { valueOf: function() { rab.resize(3); return 2; } });
check(view.join(',') === '2,1,2', 'truncated copy backward: ' + view.join(','));
