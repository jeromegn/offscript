function check(value, expected, label) {
    if (value !== expected) throw new Error(label + ": " + value);
}

function writeFields(o) {
    o.a = 11;
    o.b = 22;
    o.c = 33;
    o.d = 44;
}

function mixedFields(o) {
    o.a = o.b + o.c;
    o.d = o.a;
    o.c = 9;
}

function readFields(o) {
    var a = o.a;
    var b = o.b;
    var c = o.c;
    return a + ":" + b + ":" + c;
}

var ordinary = { a: 1, b: 2, c: 3, d: 4 };
for (var i = 0; i < 12; i++) {
    writeFields(ordinary);
    check(readFields(ordinary), "11:22:33", "plain stores");
    mixedFields(ordinary);
    check(readFields(ordinary), "55:22:9", "mixed reads and stores");
    check(ordinary.d, 55, "read after store");
}

var added = { a: 1, c: 3, d: 4 };
writeFields(added);
check(readFields(added), "11:22:33", "property addition changes slot positions");
check(added.d, 44, "store after property addition");

var effects = [];
var setter = {
    a: 1,
    set b(value) {
        effects.push(value);
        delete this.c;
        Object.defineProperty(this, "d", { value: 99, writable: false });
    },
    c: 3,
    d: 4
};
writeFields(setter);
check(effects.join(","), "22", "setter called once");
check(setter.c, 33, "store after setter's deletion");
check(setter.d, 99, "store after setter makes data read-only");

var guarded = { a: 1, b: 2, c: 3, d: 4 };
Object.defineProperty(guarded, "b", { writable: false });
writeFields(guarded);
check(readFields(guarded), "11:2:33", "non-writable data");
check(guarded.d, 44, "write after non-writable data");

var frozen = Object.freeze({ a: 1, b: 2, c: 3, d: 4 });
writeFields(frozen);
check(readFields(frozen), "1:2:3", "frozen data");
check(frozen.d, 4, "last frozen slot");

var sealed = Object.seal({ a: 1, b: 2, d: 4 });
writeFields(sealed);
check(readFields(sealed), "11:22:undefined", "sealed permits existing data writes");
check(sealed.d, 44, "write after sealed rejects addition");

var dict = { a: 1, b: 2, c: 3, d: 4 };
for (var j = 0; j < 96; j++) dict["field" + j] = j;
writeFields(dict);
check(readFields(dict), "11:22:33", "dictionary store site");
check(dict.d, 44, "last dictionary store");

var getter = {
    get a() {
        delete this.b;
        Object.defineProperty(this, "c", { get: function () { return 101; } });
        return 10;
    },
    b: 20,
    c: 30
};
check(readFields(getter), "10:undefined:101", "getter invalidates later reads");

function reassign(o, next) {
    o.a = (o = next).b;
    o.b = 8;
    o.c = 9;
}
var before = { a: 1, b: 2, c: 3 };
var after = { a: 4, b: 5, c: 6 };
reassign(before, after);
check(readFields(before), "5:2:3", "receiver snapshot before RHS reassignment");
check(readFields(after), "4:8:9", "new receiver used by following stores");
