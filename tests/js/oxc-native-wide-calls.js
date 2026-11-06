function eq(a,b) { if (a !== b) throw Error(a + ' !== ' + b); }
function collect() { return this.base + arguments.length + arguments[0] + arguments[64]; }
function C() { this.count = arguments.length; this.first = arguments[0]; this.last = arguments[64]; }
function wide(n) {
  var order = 0, gets = 0;
  function mark(i) { eq(order++, i); return n + i; }
  var obj = { base: n, get call() { gets++; return collect; } };
  var result = obj.call(mark(0), mark(1), mark(2), mark(3), mark(4), mark(5), mark(6), mark(7), mark(8), mark(9), mark(10), mark(11), mark(12), mark(13), mark(14), mark(15), mark(16), mark(17), mark(18), mark(19), mark(20), mark(21), mark(22), mark(23), mark(24), mark(25), mark(26), mark(27), mark(28), mark(29), mark(30), mark(31), mark(32), mark(33), mark(34), mark(35), mark(36), mark(37), mark(38), mark(39), mark(40), mark(41), mark(42), mark(43), mark(44), mark(45), mark(46), mark(47), mark(48), mark(49), mark(50), mark(51), mark(52), mark(53), mark(54), mark(55), mark(56), mark(57), mark(58), mark(59), mark(60), mark(61), mark(62), mark(63), mark(64));
  eq(result, 3*n + 129); eq(gets, 1); eq(order, 65);
  order = 0;
  var instance = new C(mark(0), mark(1), mark(2), mark(3), mark(4), mark(5), mark(6), mark(7), mark(8), mark(9), mark(10), mark(11), mark(12), mark(13), mark(14), mark(15), mark(16), mark(17), mark(18), mark(19), mark(20), mark(21), mark(22), mark(23), mark(24), mark(25), mark(26), mark(27), mark(28), mark(29), mark(30), mark(31), mark(32), mark(33), mark(34), mark(35), mark(36), mark(37), mark(38), mark(39), mark(40), mark(41), mark(42), mark(43), mark(44), mark(45), mark(46), mark(47), mark(48), mark(49), mark(50), mark(51), mark(52), mark(53), mark(54), mark(55), mark(56), mark(57), mark(58), mark(59), mark(60), mark(61), mark(62), mark(63), mark(64));
  eq(order, 65); eq(instance.count, 65); eq(instance.first, n); eq(instance.last, n + 64);
  return result;
}
for(var i=0;i<5;i++) wide(i);
function huge() { return collect.call({base: 1}, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 69, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 84, 85, 86, 87, 88, 89, 90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 100, 101, 102, 103, 104, 105, 106, 107, 108, 109, 110, 111, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126, 127, 128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142, 143, 144, 145, 146, 147, 148, 149, 150, 151, 152, 153, 154, 155, 156, 157, 158, 159, 160, 161, 162, 163, 164, 165, 166, 167, 168, 169, 170, 171, 172, 173, 174, 175, 176, 177, 178, 179, 180, 181, 182, 183, 184, 185, 186, 187, 188, 189, 190, 191, 192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 203, 204, 205, 206, 207, 208, 209, 210, 211, 212, 213, 214, 215, 216, 217, 218, 219, 220, 221, 222, 223, 224, 225, 226, 227, 228, 229, 230, 231, 232, 233, 234, 235, 236, 237, 238, 239, 240, 241, 242, 243, 244, 245, 246, 247, 248, 249, 250, 251, 252, 253, 254, 255, 256); }
for(var i=0;i<4;i++) eq(huge(), 322);
function* suspended() {
  return collect.call({base: 2}, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, (yield 32), 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64);
}
for(var i=0;i<4;i++) {
 var it=suspended(), r=it.next();
 eq(r.value, 32); eq(r.done, false);
 r=it.next(32); eq(r.value, 131); eq(r.done,true);
}
function derived() {
 class Base { constructor() { this.count=arguments.length; this.last=arguments[64]; } }
 class Child extends Base { constructor() { super(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64); } }
 var child=new Child(); eq(child.count,65); eq(child.last,64);
}
for(var i=0;i<4;i++) derived();
function tail(n) {
 'use strict';
 if(!n) return arguments.length;
 return tail(n - 1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63);
}
for(var i=0;i<4;i++) eq(tail(3),65);
print('oxc wide calls ok');
