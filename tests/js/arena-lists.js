// Parser arena list staging: empty, inline, spill, and arena-growth boundaries.
function check(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var order = '';
function item(n) { order += n + ','; return n; }
function sum() {
    var result = 0;
    for (var i = 0; i < arguments.length; i++) result += arguments[i];
    return result;
}
order = '';
check(sum(), 0);
check(order, '');
check([].length, 0);
check(Object.keys({}).length, 0);
check((function () { var x = 0; return x; })(), 0);
order = '';
check(sum(item(0)), 0);
check(order, '0,');
check([0].length, 1);
check(Object.keys({p0: 0}).length, 1);
check((function () { var x = 0; x += 0; return x; })(), 0);
order = '';
check(sum(item(0), item(1)), 1);
check(order, '0,1,');
check([0, 1].length, 2);
check(Object.keys({p0: 0, p1: 1}).length, 2);
check((function () { var x = 0; x += 0; x += 1; return x; })(), 1);
order = '';
check(sum(item(0), item(1), item(2), item(3)), 6);
check(order, '0,1,2,3,');
check([0, 1, 2, 3].length, 4);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3}).length, 4);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; return x; })(), 6);
order = '';
check(sum(item(0), item(1), item(2), item(3), item(4)), 10);
check(order, '0,1,2,3,4,');
check([0, 1, 2, 3, 4].length, 5);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3, p4: 4}).length, 5);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; x += 4; return x; })(), 10);
order = '';
check(sum(item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15)), 120);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,');
check([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15].length, 16);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15}).length, 16);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; x += 4; x += 5; x += 6; x += 7; x += 8; x += 9; x += 10; x += 11; x += 12; x += 13; x += 14; x += 15; return x; })(), 120);
order = '';
check(sum(item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16)), 136);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,');
check([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16].length, 17);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16}).length, 17);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; x += 4; x += 5; x += 6; x += 7; x += 8; x += 9; x += 10; x += 11; x += 12; x += 13; x += 14; x += 15; x += 16; return x; })(), 136);
order = '';
check(sum(item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16), item(17), item(18), item(19), item(20), item(21), item(22), item(23), item(24), item(25), item(26), item(27), item(28), item(29), item(30), item(31), item(32)), 528);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,');
check([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32].length, 33);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16, p17: 17, p18: 18, p19: 19, p20: 20, p21: 21, p22: 22, p23: 23, p24: 24, p25: 25, p26: 26, p27: 27, p28: 28, p29: 29, p30: 30, p31: 31, p32: 32}).length, 33);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; x += 4; x += 5; x += 6; x += 7; x += 8; x += 9; x += 10; x += 11; x += 12; x += 13; x += 14; x += 15; x += 16; x += 17; x += 18; x += 19; x += 20; x += 21; x += 22; x += 23; x += 24; x += 25; x += 26; x += 27; x += 28; x += 29; x += 30; x += 31; x += 32; return x; })(), 528);
order = '';
check(sum(item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16), item(17), item(18), item(19), item(20), item(21), item(22), item(23), item(24), item(25), item(26), item(27), item(28), item(29), item(30), item(31), item(32), item(33), item(34), item(35), item(36), item(37), item(38), item(39), item(40), item(41), item(42), item(43), item(44), item(45), item(46), item(47), item(48), item(49), item(50), item(51), item(52), item(53), item(54), item(55), item(56), item(57), item(58), item(59), item(60), item(61), item(62), item(63), item(64)), 2080);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64,');
check([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64].length, 65);
check(Object.keys({p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16, p17: 17, p18: 18, p19: 19, p20: 20, p21: 21, p22: 22, p23: 23, p24: 24, p25: 25, p26: 26, p27: 27, p28: 28, p29: 29, p30: 30, p31: 31, p32: 32, p33: 33, p34: 34, p35: 35, p36: 36, p37: 37, p38: 38, p39: 39, p40: 40, p41: 41, p42: 42, p43: 43, p44: 44, p45: 45, p46: 46, p47: 47, p48: 48, p49: 49, p50: 50, p51: 51, p52: 52, p53: 53, p54: 54, p55: 55, p56: 56, p57: 57, p58: 58, p59: 59, p60: 60, p61: 61, p62: 62, p63: 63, p64: 64}).length, 65);
check((function () { var x = 0; x += 0; x += 1; x += 2; x += 3; x += 4; x += 5; x += 6; x += 7; x += 8; x += 9; x += 10; x += 11; x += 12; x += 13; x += 14; x += 15; x += 16; x += 17; x += 18; x += 19; x += 20; x += 21; x += 22; x += 23; x += 24; x += 25; x += 26; x += 27; x += 28; x += 29; x += 30; x += 31; x += 32; x += 33; x += 34; x += 35; x += 36; x += 37; x += 38; x += 39; x += 40; x += 41; x += 42; x += 43; x += 44; x += 45; x += 46; x += 47; x += 48; x += 49; x += 50; x += 51; x += 52; x += 53; x += 54; x += 55; x += 56; x += 57; x += 58; x += 59; x += 60; x += 61; x += 62; x += 63; x += 64; return x; })(), 2080);
check(sum(1, sum(2, 3), 4), 10);
check([1, [2, 3], 4,].length, 3);
check(({a: 1, b: {c: 2},}).b.c, 2);
check((function () { 'use strict'; 'another directive'; return 7; })(), 7);
