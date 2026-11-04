// A factory's eager child's site must remain identical across factory tier-up.
function identity(template) { return template; }
function factory(x) { return function () { return identity`head${x}tail`; }; }
var cold = factory(1), hot = factory(2), later = factory(3);
var first = cold();
print(first === hot()); print(first === later()); print(first === cold());
print(first.raw.join('|'));
