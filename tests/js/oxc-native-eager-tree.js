// BigInt keeps these children eager; every descendant still uses catalog plans.
function make(seed) {
  return function tree(value = arguments[0]) {
    var exact = 0n;
    let captured = seed + value;
    function child(extra) { return captured + extra + arguments.length; }
    return [child, () => captured, function self(n) { return n ? self(n - 1) + 1 : captured; }, exact];
  };
}
for (var i = 0; i < 4; i++) {
  var first = make(10)(2), second = make(20)(3);
  if (first[0](4) !== 17 || first[1]() !== 12 || first[2](2) !== 14 || first[3] !== 0n) throw Error('first tree');
  if (second[0](4) !== 28 || second[1]() !== 23 || first[1]() !== 12) throw Error('independent captures');
  if (first[0].name !== 'child' || first[0].length !== 1 || first[2].name !== 'self') throw Error('child metadata');
}
// Parameter defaults and lexical iteration captures must retain their cells.
function maker() {
  return function eager(value = () => arguments[1]) {
    var exact = 0n;
    let result = [];
    for (let i = 0; i < 3; i++) result.push(() => i);
    return [value(), result, exact];
  };
}
for (var j = 0; j < 4; j++) {
  var result = maker()(undefined, 7);
  if (result[0] !== 7 || result[1][0]() !== 0 || result[1][2]() !== 2) throw Error('parameter and iteration cells');
}
print('eager tree ok');
