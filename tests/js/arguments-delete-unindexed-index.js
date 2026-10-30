// Deleting a mapped arguments index unmaps it from its parameter, also when
// the index's name is not one the module names elsewhere (then the delete
// finds the property by an interned name, which cannot be mapped back to the
// index). Each function uses only its own index, so no literal elsewhere puts
// the name in the module's name index.
function one(a, b, c) {
  delete arguments[1];
  return (1 in arguments) + " " + b;
}
function two(a, b, c) {
  delete arguments[2];
  c = 30;
  return (2 in arguments) + " " + arguments[2] + " " + Object.keys(arguments).join();
}
function both(a, b, c) {
  delete arguments[0];
  delete arguments[1];
  var seen = [];
  Array.prototype.reduce.call(arguments, function (previous, current, index) {
    seen.push(previous + ":" + current + "@" + index);
    return current;
  });
  return seen.join();
}
function written(a, b, c) {
  delete arguments[2];
  arguments[2] = 7;
  c = 8;
  return arguments[2] + " " + c;
}
print(one(0, 1, 2, 3));
print(two(0, 1, 2, 3));
print(both(0, 1, 2, 3));
print(written(0, 1, 2, 3));
