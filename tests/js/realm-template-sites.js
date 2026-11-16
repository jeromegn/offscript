function check(value, message) { if (!value) throw Error(message); }
function tag(strings) { return strings; }
function factory(value) { return function () { return tag`head${value}tail`; }; }
var cold = factory(1), hot = factory(2), first = cold();
for (var i=0;i<20;i++) {
  check(cold() === first && hot() === first, 'same parse node in closures and across tiers');
  check(Object.getPrototypeOf(first) === Array.prototype, 'template prototype');
  check(Object.getPrototypeOf(first.raw) === Array.prototype, 'raw prototype');
  check(Object.isFrozen(first) && Object.isFrozen(first.raw), 'frozen arrays');
}
check(factory(99)()===first, 'fresh closure after factory tier-up');
function nested() { return tag`outer${tag`inner`}`; }
var outer = nested();
check(outer === nested() && outer !== first, 'nested site identity');
check(first.raw.join('|') === 'head|tail', 'raw content');
function invalid() { return tag`\unicode`; }
check(invalid()[0] === undefined && invalid().raw[0] === '\\unicode', 'invalid cooked escape');
var manySites = [function(){return tag`site0`},function(){return tag`site1`},function(){return tag`site2`},function(){return tag`site3`},function(){return tag`site4`},function(){return tag`site5`},function(){return tag`site6`},function(){return tag`site7`},function(){return tag`site8`},function(){return tag`site9`},function(){return tag`site10`},function(){return tag`site11`},function(){return tag`site12`},function(){return tag`site13`},function(){return tag`site14`},function(){return tag`site15`},function(){return tag`site16`},function(){return tag`site17`},function(){return tag`site18`},function(){return tag`site19`},function(){return tag`site20`},function(){return tag`site21`},function(){return tag`site22`},function(){return tag`site23`}];
var manyFirst=manySites.map(function(f){return f()});
for(var k=0;k<manySites.length;k++)check(manySites[k]()===manyFirst[k],"site identity after growth");
print('template sites ok');
