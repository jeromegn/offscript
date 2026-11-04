'use strict';
function sharedTailCheck(value, expected) { if (value !== expected) throw value; }
function makeSharedTail(seed) {
  var self;
  self = function(n) { if (n > 0) return self(n - 1); return seed; };
  return self;
}
function makeParameterTail(seed, self = function(n) {
  if (n > 0) return self(n - 1);
  return seed;
}) {
  var seed = seed + 1;
  return self;
}
var sharedFirst = makeSharedTail(3);
var sharedSecond = makeSharedTail(9);
var parameterFirst = makeParameterTail(11);
var parameterSecond = makeParameterTail(23);
sharedTailCheck(sharedFirst(1500), 3);
sharedTailCheck(sharedSecond(1500), 9);
sharedTailCheck(parameterFirst(1500), 11);
sharedTailCheck(parameterSecond(1500), 23);
for (var step = 0; step < 5; step++) {
  sharedTailCheck(sharedFirst(step), 3);
  sharedTailCheck(sharedSecond(step), 9);
  sharedTailCheck(parameterFirst(step), 11);
  sharedTailCheck(parameterSecond(step), 23);
}
print('tier0 shared tail ok');
