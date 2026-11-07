function eq(a, b) { if (a !== b) throw new Error(String(a) + ' != ' + String(b)); }
function make() {
    return class {
        get .5() { return 1; }
        static get .5() { return 2; }
        get 1e-7() { return 3; }
        static get 1e21() { return 4; }
        1e-7 = function() {};
        static 1e21 = function() {};
    };
}
for (var i = 0; i < 4; i++) {
    var C = make(), c = new C();
    eq(c['0.5'], 1); eq(C['0.5'], 2);
    eq(c['1e-7'].name, '1e-7'); eq(C['1e+21'].name, '1e+21');
    eq(Object.getOwnPropertyDescriptor(C.prototype, '1e-7').get.name, 'get 1e-7');
    eq(Object.getOwnPropertyDescriptor(C, '1e+21').get, undefined);
}
print('numeric class keys ok');
