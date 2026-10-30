function check(value, label) { if (!value) throw new Error(label); }

// Array.prototype.keys on a typed array iterates its length; once a fixed-length view is out of
// bounds, the iterator's next throws a TypeError instead of reporting length 0.
var rab = new ArrayBuffer(4, { maxByteLength: 8 });
var fixed = new Uint8Array(rab, 0, 4);
var tracking = new Uint8Array(rab, 0);
check(Array.from(Array.prototype.keys.call(fixed)).length === 4, 'in-bounds fixed view keys');
rab.resize(2);
var threw = false;
try { Array.from(Array.prototype.keys.call(fixed)); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'out-of-bounds fixed view throws on iteration');
check(Array.from(Array.prototype.keys.call(tracking)).length === 2, 'length-tracking view follows the resize');
