var foreign = 101;
function local() { var foreign = 1; return foreign; }
function free() { return foreign; }
function parent(seed) {
    let value = seed;
    function mutate(delta) { value += delta; return () => value; }
    function other() { return foreign; }
    return [mutate(2), other];
}
function fallback(seed) {
    try {
        function child() { return foreign + seed; }
        return child;
    } finally { foreign += 1; }
}
// Small and large function bodies surround the unsupported parent. All bodies
// must retain the same lexical ownership after falling back to eager parsing.
function broad(data) {
    return data.p0 + data.p1 + data.p2 + data.p3 + data.p4 + data.p5 + data.p6 + data.p7 + data.p8 + data.p9 + data.p10 + data.p11 + data.p12 + data.p13 + data.p14 + data.p15 + data.p16 + data.p17 + data.p18 + data.p19 + data.p20 + data.p21 + data.p22 + data.p23 + data.p24 + data.p25 + data.p26 + data.p27 + data.p28 + data.p29 + data.p30 + data.p31 + data.p32 + data.p33 + data.p34 + data.p35 + data.p36 + data.p37 + data.p38 + data.p39 + data.p40 + data.p41 + data.p42 + data.p43 + data.p44 + data.p45 + data.p46 + data.p47 + data.p48 + data.p49 + data.p50 + data.p51 + data.p52 + data.p53 + data.p54 + data.p55 + data.p56 + data.p57 + data.p58 + data.p59 + data.p60 + data.p61 + data.p62 + data.p63 + data.p64 + data.p65 + data.p66 + data.p67 + data.p68 + data.p69 + data.p70 + data.p71 + data.p72 + data.p73 + data.p74 + data.p75 + data.p76 + data.p77 + data.p78 + data.p79 + data.p80 + data.p81 + data.p82 + data.p83 + data.p84 + data.p85 + data.p86 + data.p87 + data.p88 + data.p89;
}
function after() { return foreign; }
var saved = parent(10);
print([local(), free(), saved[0](), saved[1]()].join(','));
var recovered = fallback(5);
print([after(), recovered()].join(','));
foreign = 200;
print([free(), saved[1](), recovered()].join(','));
function regex(value) { return /a+/g.test(value); }
function Constructor(seed) { this.read = () => [new.target === Constructor, seed]; }
class Base { method() { return foreign; } }
class Derived extends Base { method() { return () => super.method() + 1; } }
print([regex('baa'), new Constructor(6).read().join(':'), new Derived().method()()].join(','));
