function eq(a, b) { if (a !== b) throw new Error('binding: ' + a + ' != ' + b); }
function argumentsLoop() {
  var sum = 0;
  for (var i = 0; i < arguments.length; i++) sum += arguments[i];
  return sum;
}
eq(argumentsLoop(1, 2, 3, 4), 10); eq(argumentsLoop(), 0);
function retainArguments(x) {
  var saved = arguments, y = 1;
  arguments = {0:100,length:1};
  function read() { return saved[0] + y; }
  y = 2;
  return [read, arguments[0]];
}
var first = retainArguments(10), second = retainArguments(20);
eq(first[0](), 12); eq(second[0](), 22); eq(first[1], 100);
function argumentShadow(x) {
  var saved = arguments;
  try { throw 7; } catch (arguments) { eq(arguments, 7); }
  eq(arguments, saved); return arguments[0];
}
eq(argumentShadow(19), 19);
function fallbackLoop(n) {
  var sum = 0;
  for (var i = 0; i < n; i++) {
    try {
      let step = i + 1;
      sum += step;
      if (i === 2) throw 5;
    } catch (error) { sum += error; }
    finally { sum++; }
  }
  return sum;
}
eq(fallbackLoop(4), 19);
function shadows(x) {
  var total = x;
  { let step = 20; total += step; }
  try {throw 7;} catch (x) {total += x;}
  eq(x, 3); return total;
}
eq(shadows(3), 30);
function exceptions() {
  var value = 10, saved = [];
  for (var i = 0; i < 3; i++) {
    try { throw i; }
    catch (error) { saved.push(function () {value++;return error + value;}); }
  }
  return [saved, function () {return value;}];
}
var closures = exceptions();
eq(closures[0][0](), 11); eq(closures[0][1](), 13); eq(closures[0][2](), 15); eq(closures[1](), 13);
function outerCell(start) {
  var shared = start;
  function child(n) {
    var result = 0;
    try {shared += n;result = shared;} finally {shared++;}
    return result;
  }
  return [child, function () {return shared;}];
}
var a = outerCell(5), b = outerCell(50);
eq(a[0](2), 7); eq(a[1](), 8); eq(b[0](3), 53); eq(a[1](), 8);
function reentrant() {
  var count = 1;
  function rhs() {count = 10;return 2;}
  try { count += rhs(); } finally { eq(count, 3); }
  return count;
}
eq(reentrant(), 3);
function finalizer() {
  var result = 0;
  function read() {return result;}
  try { result = 4; return read; } finally {result = 9;}
}
eq(finalizer()(), 9);
function fallbackHoisting(n) {
  var before = later;
  try { var later = n; } catch (e) { later = -1; }
  eq(before, undefined); return later;
}
eq(fallbackHoisting(12), 12);
var changingGlobal = 1;
function readGlobal() {try {return changingGlobal;} finally {}}
eq(readGlobal(), 1); changingGlobal = 4; eq(readGlobal(), 4);
function checkedConst() {const fixed = 1;fixed = 2;}
var threw = false;
try {checkedConst();} catch (e) {threw = true;}
eq(threw, true);
function fallbackTypeof() {var local;try {return typeof local + ':' + typeof absentGlobal;} finally {}}
eq(fallbackTypeof(), 'undefined:undefined');
print('binding extensions ok');
