function onceLoop() {
  var result = 0;
  for (var i = 0; i < 20000; i++) result += i & 1;
  return result;
}
print(onceLoop());
