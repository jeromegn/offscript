function check(value, expected) { if (value !== expected) throw new Error(value + ' !== ' + expected); }
function classes() {
  var result = [];
  for (let i = 0; i < 3; i++) result.push(class { value = i; #private = i; read() { return this.#private; } });
  for (const k of [4, 5]) result.push(class { value = k; });
  for (const key in {a: 1, b: 2}) result.push(class { value = key; });
  return result;
}
for (var pass = 0; pass < 4; ++pass) {
  var list = classes();
  var values = list.map(function(C) { return new C().value; });
  check(values.join(','), '0,1,2,4,5,a,b');
  check(new list[0]().read(), 0); check(new list[1]().read(), 1); check(new list[2]().read(), 2);
}
print('tier0 class field captures ok');
