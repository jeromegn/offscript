function property(seed, key) {
  return { [key]: class { read() { return seed; } }, plain: class { read() { return seed + 1; } } };
}
for (var i = 0; i < 4; i++) {
  var key = Symbol('key');
  var value = property(i, key);
  if (value[key].name !== '[key]' || value.plain.name !== 'plain' || new value[key]().read() !== i || new value.plain().read() !== i + 1) throw new Error('class property naming');
}
print('oxc native class properties ok');
