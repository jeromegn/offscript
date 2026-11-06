// Promotion can skip outer scopes only for names proved global by the stencil.
var promotedGlobal = 10;
function check(a, b) { if (a !== b) throw new Error(String(a) + ' != ' + String(b)); }
function globalRead() { return promotedGlobal; }
function factory(value) {
    var promotedGlobal = value;
    return { read: () => promotedGlobal, bump: () => ++promotedGlobal,
        global: function() { return globalRead(); } };
}
var a = factory(1), b = factory(20);
for (var i = 0; i < 4; i++) {
    check(a.read(), i + 1); check(a.bump(), i + 2);
    check(b.read(), 20); check(a.global(), 10); check(globalRead(), 10);
}
promotedGlobal = 30;
check(a.global(), 30); check(globalRead(), 30);
// Block names and named-expression self bindings stay local after promotion.
let recurse = function self(n) { return n ? self(n - 1) + 1 : promotedGlobal; };
for (let j = 0; j < 4; j++) check(recurse(3), 33);
var blockRead;
{ let promotedGlobal = 99; blockRead = () => promotedGlobal; }
for (let j = 0; j < 4; j++) check(blockRead(), 99);
print('ok');
