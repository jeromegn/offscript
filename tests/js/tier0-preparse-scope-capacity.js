var outside = 7;
function factory(seed) {
    var a = seed, b = 2, c = 3, d = 4, e = 5, f = 6, g = 7, h = 8;
    var i = 9, j = 10, k = 11, l = 12, m = 13, n = 14, o = 15, p = 16;
    var q = 17, r = 18, s = 19, t = 20, a;
    let local = a + b + c + d + e + f + g + h + i + j + k + l + m + n + o + p + q + r + s + t;
    function update(delta) { local += delta; return local + outside; }
    {
        let local = seed * 10;
        return [update, () => local + outside, () => this.offset + arguments[0]];
    }
}
var first = factory.call({offset: 30}, 1);
var second = factory.call({offset: 40}, 2);
print([first[0](3), first[1](), first[2]()].join(' '));
print([second[0](4), second[1](), second[2]()].join(' '));
outside = 100;
print([first[0](1), first[1](), first[2]()].join(' '));
print([second[0](1), second[1](), second[2]()].join(' '));
function Constructor(value) {
    this.read = () => [new.target === Constructor, value + outside];
}
var instance = new Constructor(5);
print(instance.read().join(','));
