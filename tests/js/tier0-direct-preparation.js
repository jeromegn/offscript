var prepGlobal = 7;
let prepLexical = 3;
function prepFactory(n) {
    let captured = n;
    return function nativeChild(delta) {
        return /x/.test('x') ? captured + delta + prepGlobal + prepLexical : -1;
    };
}
var prepChild = prepFactory(20);
print([prepChild(2), prepChild(3), prepChild.length, prepChild.name].join(' '));
var prepNamed = function recurse(n) { return n ? recurse(n - 1) + 1 : 0; };
print([prepNamed(4), prepNamed(5), prepNamed.name].join(' '));
function prepArrow() { return () => this.value; }
var prepArrowValue = prepArrow.call({value: 41});
print([prepArrowValue(), prepArrowValue()].join(' '));
print(prepFactory.toString().indexOf('function prepFactory(n)') === 0);
