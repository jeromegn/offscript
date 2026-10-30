function check(value, label) { if (!value) throw new Error(label); }
// BoundFunction [[Construct]] replaces newTarget with its target when newTarget
// is the bound function itself, at every bound level.
var newTarget;
function A() { newTarget = new.target; }
var B = A.bind();
var C = B.bind();
var constructed = Reflect.construct(C, [], B);
check(newTarget === A, 'newTarget through two bound levels');
check(Object.getPrototypeOf(constructed) === A.prototype, 'prototype through two bound levels');
Reflect.construct(B, [], B);
check(newTarget === A, 'newTarget through one bound level');
var viaNew = new C();
check(newTarget === A && Object.getPrototypeOf(viaNew) === A.prototype, 'new on a bound chain');
