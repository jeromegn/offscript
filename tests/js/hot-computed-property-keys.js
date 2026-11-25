function equal(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}

function read(receiver, key) {
    return receiver[key];
}

const ownSymbol = Symbol('own');
const parent = { get inherited() { return this.hot + 1; } };
const row = Object.create(parent);
row.hot = 10;
row[1] = 20;
row[ownSymbol] = 30;
const dynamic = ['uncatalogued', Math.abs(-12345)].join('-');
row[dynamic] = 40;

for (let i = 0; i < 8; ++i) {
    equal(read(row, 'hot'), 10);
    equal(read(row, 'inherited'), 11);
    equal(read(row, 1), 20);
    equal(read(row, '1'), 20);
    equal(read(row, ownSymbol), 30);
    equal(read(row, dynamic), 40);
    equal(read(row, 'absent'), undefined);
}

const array = [100, 200];
array['01'] = 300;
array[ownSymbol] = 400;
equal(read(array, 1), 200);
equal(read(array, '1'), 200);
equal(read(array, '01'), 300);
equal(read(array, ownSymbol), 400);
equal(read(array, { [Symbol.toPrimitive]() { return ownSymbol; } }), 400);

const typed = new Uint8Array([7, 8]);
equal(read(typed, -0), 7);
equal(read(typed, 0.5), undefined);
equal(read('abc', 1), 'b');
equal(read('abc', 1.5), undefined);

let converted = false;
try {
    read(null, { toString() { converted = true; return 'hot'; } });
    throw new Error('missing TypeError');
} catch (error) {
    if (!(error instanceof TypeError)) throw error;
}
equal(converted, false);
