function catalogAssert(value, label) {
    if (!value) throw new Error(label);
}

/* 😀 before function source offsets */ const catalogArrow = (x, y = 2) => x + y;
catalogAssert(catalogArrow.length === 1, 'arrow length');
catalogAssert(catalogArrow.toString().includes('(x, y = 2)'), 'arrow source');
function catalogOuter(a, b = 2, ...rest) {
    let cell = a;
    const read = () => [++cell, this.tag, arguments[0], rest.length];
    return read;
}
catalogAssert(catalogOuter.length === 1, 'ordinary length');
const catalogRead = catalogOuter.call({tag: 7}, 3, 4, 5);
catalogAssert(catalogRead().join(',') === '4,7,3,1', 'lexical captures');
catalogAssert(catalogRead().join(',') === '5,7,3,1', 'shared cell');
function catalogMapped(a) { arguments[0] = 9; return a; }
catalogAssert(catalogMapped(1) === 9, 'mapped parameter');
function catalogStrict(a) { 'use strict'; arguments[0] = 9; return a; }
catalogAssert(catalogStrict(1) === 1, 'strict parameter');
const catalogObject = {
    method(a, b = 1) { return a + b; },
    get value() { return 8; },
    *generator(a) { yield a; }
};
catalogAssert(catalogObject.method.length === 1 && catalogObject.method(3) === 4, 'method');
catalogAssert(catalogObject.value === 8 && catalogObject.generator(6).next().value === 6, 'accessors and generator');
class CatalogBase { constructor(x) { this.x = x; } }
class CatalogChild extends CatalogBase {
    #cell = 4;
    constructor(x) { super(x); }
    read(a = 1) { return () => this.#cell + this.x + a; }
}
catalogAssert(new CatalogChild(5).read()() === 10, 'class private capture');
const catalogIterations = [];
for (let value of [2, 4]) catalogIterations.push(() => value);
catalogAssert(catalogIterations[0]() === 2 && catalogIterations[1]() === 4, 'iteration scopes');
print('oxc function catalog ok');
