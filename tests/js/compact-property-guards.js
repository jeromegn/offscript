// Named stores recheck the saved receiver after evaluating the right-hand side.
function eq(actual, expected) {
    if (!Object.is(actual, expected)) throw Error(actual + ' !== ' + expected);
}

function change(record, next) {
    record.link = next;
    var value = record.link, seen = record.seen;
    return [value, seen];
}

function replace(record, other) {
    record.link = (record = other, 41);
    var value = record.link, seen = record.seen;
    return [value, seen];
}

function run() {
    var row = { link: 0, seen: 7 };
    for (let n = 0; n < 30; n++) {
        var updated = change(row, n);
        eq(updated[0], n);
        eq(updated[1], 7);
    }

    var other = { link: 12, seen: 5 };
    eq(replace(row, other).join(), '12,5');
    eq(row.link, 41);
    var log = '';
    Object.defineProperty(row, 'link', {
        configurable: true,
        get() { log += 'g'; return this.seen + 1; },
        set(v) { log += 's'; this.seen = v; }
    });
    eq(change(row, 12).join(), '13,12');
    eq(log, 'sg');
    delete row.link;
    var proto = {
        set link(v) { log += 'p'; this.seen = v * 3; },
        get link() { log += 'q'; return -1; }
    };
    Object.setPrototypeOf(row, proto);
    eq(change(row, 9).join(), '-1,27');
    eq(log, 'sgpq');
    var proxy = new Proxy(other, {
        set(obj, key, v) { log += key; obj[key] = v + 1; return true; },
        get(obj, key) { log += key; return obj[key]; }
    });
    eq(change(proxy, 4).join(), '5,5');
    eq(log, 'sgpqlinklinkseen');
}
run();
console.log('compact guards ok');
