function check(value, label) { if (!value) throw new Error(label); }

// IntegerIndexedElementSet: a canonical numeric key ends the prototype walk on
// a typed array, so an accessor further up the chain is unreachable.
var keys = [1, 1.5, -1];
for (var k = 0; k < keys.length; k++) {
    var key = keys[k];
    var setterCalls = 0;
    Object.defineProperty(Int8Array.prototype, key, {
        get: function() { throw new Error('getter unreachable'); },
        set: function(v) { setterCalls++; throw new Error('setter unreachable'); },
        configurable: true
    });
    var target = new Int8Array(1);
    var receiver = Object.create(target);
    receiver[key] = 5;
    check(setterCalls === 0, 'invalid index does not reach prototype setter ' + key);
    check(!receiver.hasOwnProperty(key), 'invalid index creates no receiver property ' + key);
    check(!target.hasOwnProperty(key), 'invalid index creates no target property ' + key);
    check(delete Int8Array.prototype[key], 'cleanup ' + key);
}

// Reflect.set with the typed array as the receiver stores through the view,
// converting the value even when the index is out of range.
var recv = new Int32Array(10);
var obj = Object.create(recv);
var valueOfCalls = 0;
var value = { valueOf: function() { valueOfCalls++; return 1; } };
check(Reflect.set(obj, 100, value, recv) === true, 'out-of-range receiver-is-proto set succeeds');
check(valueOfCalls === 1, 'value converted once for receiver-is-proto set');

// A receiver that is a regular array in the chain of a typed array never gets
// the element for an invalid index.
var arrTarget = new Int8Array(1);
var arr = Object.setPrototypeOf([], arrTarget);
arr[1] = 5;
check(!arr.hasOwnProperty(1), 'array receiver gets no invalid element');
check(arr.length === 0, 'array receiver length unchanged');

// Direct element writes still update the view.
var view = new Int8Array(2);
view[1] = 9;
check(view[1] === 9, 'in-bounds element write');
view[1.5] = 3;
check(!view.hasOwnProperty('1.5'), 'fractional key is not stored');
