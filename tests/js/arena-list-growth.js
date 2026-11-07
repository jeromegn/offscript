// Exact-size parser lists must preserve order, results, and rest bindings.
function check(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
var order = '';
function item(n) { order += n + ','; return n; }
order = '';
check((item(0), item(1)), 1);
check(order, '0,1,');
order = '';
item(0), item(1);
check(order, '0,1,');
order = '';
check(`${item(0)}${item(1)}`, '01');
check(order, '0,1,');
var [a2, b2_1, ...rest2] = [0, 1, 2, 3];
check(a2, 0);
check(b2_1, 1);
check(rest2.join(), '2,3');
var {p0: c2_0, p1: c2_1, ...objrest2} = {p0: 0, p1: 1, p2: 2};
check(c2_1, 1);
check(objrest2.p2, 2);
class List2 {
    p0() { return 0; }
    p1() { return 1; }
}
check(new List2().p1(), 1);
order = '';
check((item(0), item(1), item(2)), 2);
check(order, '0,1,2,');
order = '';
item(0), item(1), item(2);
check(order, '0,1,2,');
order = '';
check(`${item(0)}${item(1)}${item(2)}`, '012');
check(order, '0,1,2,');
var [a3, b3_1, b3_2, ...rest3] = [0, 1, 2, 3, 4];
check(a3, 0);
check(b3_2, 2);
check(rest3.join(), '3,4');
var {p0: c3_0, p1: c3_1, p2: c3_2, ...objrest3} = {p0: 0, p1: 1, p2: 2, p3: 3};
check(c3_2, 2);
check(objrest3.p3, 3);
class List3 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
}
check(new List3().p2(), 2);
order = '';
check((item(0), item(1), item(2), item(3)), 3);
check(order, '0,1,2,3,');
order = '';
item(0), item(1), item(2), item(3);
check(order, '0,1,2,3,');
order = '';
check(`${item(0)}${item(1)}${item(2)}${item(3)}`, '0123');
check(order, '0,1,2,3,');
var [a4, b4_1, b4_2, b4_3, ...rest4] = [0, 1, 2, 3, 4, 5];
check(a4, 0);
check(b4_3, 3);
check(rest4.join(), '4,5');
var {p0: c4_0, p1: c4_1, p2: c4_2, p3: c4_3, ...objrest4} = {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4};
check(c4_3, 3);
check(objrest4.p4, 4);
class List4 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
    p3() { return 3; }
}
check(new List4().p3(), 3);
order = '';
check((item(0), item(1), item(2), item(3), item(4)), 4);
check(order, '0,1,2,3,4,');
order = '';
item(0), item(1), item(2), item(3), item(4);
check(order, '0,1,2,3,4,');
order = '';
check(`${item(0)}${item(1)}${item(2)}${item(3)}${item(4)}`, '01234');
check(order, '0,1,2,3,4,');
var [a5, b5_1, b5_2, b5_3, b5_4, ...rest5] = [0, 1, 2, 3, 4, 5, 6];
check(a5, 0);
check(b5_4, 4);
check(rest5.join(), '5,6');
var {p0: c5_0, p1: c5_1, p2: c5_2, p3: c5_3, p4: c5_4, ...objrest5} = {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5};
check(c5_4, 4);
check(objrest5.p5, 5);
class List5 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
    p3() { return 3; }
    p4() { return 4; }
}
check(new List5().p4(), 4);
order = '';
check((item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15)), 15);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,');
order = '';
item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,');
order = '';
check(`${item(0)}${item(1)}${item(2)}${item(3)}${item(4)}${item(5)}${item(6)}${item(7)}${item(8)}${item(9)}${item(10)}${item(11)}${item(12)}${item(13)}${item(14)}${item(15)}`, '0123456789101112131415');
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,');
var [a16, b16_1, b16_2, b16_3, b16_4, b16_5, b16_6, b16_7, b16_8, b16_9, b16_10, b16_11, b16_12, b16_13, b16_14, b16_15, ...rest16] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17];
check(a16, 0);
check(b16_15, 15);
check(rest16.join(), '16,17');
var {p0: c16_0, p1: c16_1, p2: c16_2, p3: c16_3, p4: c16_4, p5: c16_5, p6: c16_6, p7: c16_7, p8: c16_8, p9: c16_9, p10: c16_10, p11: c16_11, p12: c16_12, p13: c16_13, p14: c16_14, p15: c16_15, ...objrest16} = {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16};
check(c16_15, 15);
check(objrest16.p16, 16);
class List16 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
    p3() { return 3; }
    p4() { return 4; }
    p5() { return 5; }
    p6() { return 6; }
    p7() { return 7; }
    p8() { return 8; }
    p9() { return 9; }
    p10() { return 10; }
    p11() { return 11; }
    p12() { return 12; }
    p13() { return 13; }
    p14() { return 14; }
    p15() { return 15; }
}
check(new List16().p15(), 15);
order = '';
check((item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16)), 16);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,');
order = '';
item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,');
order = '';
check(`${item(0)}${item(1)}${item(2)}${item(3)}${item(4)}${item(5)}${item(6)}${item(7)}${item(8)}${item(9)}${item(10)}${item(11)}${item(12)}${item(13)}${item(14)}${item(15)}${item(16)}`, '012345678910111213141516');
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,');
var [a17, b17_1, b17_2, b17_3, b17_4, b17_5, b17_6, b17_7, b17_8, b17_9, b17_10, b17_11, b17_12, b17_13, b17_14, b17_15, b17_16, ...rest17] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18];
check(a17, 0);
check(b17_16, 16);
check(rest17.join(), '17,18');
var {p0: c17_0, p1: c17_1, p2: c17_2, p3: c17_3, p4: c17_4, p5: c17_5, p6: c17_6, p7: c17_7, p8: c17_8, p9: c17_9, p10: c17_10, p11: c17_11, p12: c17_12, p13: c17_13, p14: c17_14, p15: c17_15, p16: c17_16, ...objrest17} = {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16, p17: 17};
check(c17_16, 16);
check(objrest17.p17, 17);
class List17 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
    p3() { return 3; }
    p4() { return 4; }
    p5() { return 5; }
    p6() { return 6; }
    p7() { return 7; }
    p8() { return 8; }
    p9() { return 9; }
    p10() { return 10; }
    p11() { return 11; }
    p12() { return 12; }
    p13() { return 13; }
    p14() { return 14; }
    p15() { return 15; }
    p16() { return 16; }
}
check(new List17().p16(), 16);
order = '';
check((item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16), item(17), item(18), item(19), item(20), item(21), item(22), item(23), item(24), item(25), item(26), item(27), item(28), item(29), item(30), item(31), item(32), item(33), item(34), item(35), item(36), item(37), item(38), item(39), item(40), item(41), item(42), item(43), item(44), item(45), item(46), item(47), item(48), item(49), item(50), item(51), item(52), item(53), item(54), item(55), item(56), item(57), item(58), item(59), item(60), item(61), item(62), item(63), item(64)), 64);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64,');
order = '';
item(0), item(1), item(2), item(3), item(4), item(5), item(6), item(7), item(8), item(9), item(10), item(11), item(12), item(13), item(14), item(15), item(16), item(17), item(18), item(19), item(20), item(21), item(22), item(23), item(24), item(25), item(26), item(27), item(28), item(29), item(30), item(31), item(32), item(33), item(34), item(35), item(36), item(37), item(38), item(39), item(40), item(41), item(42), item(43), item(44), item(45), item(46), item(47), item(48), item(49), item(50), item(51), item(52), item(53), item(54), item(55), item(56), item(57), item(58), item(59), item(60), item(61), item(62), item(63), item(64);
check(order, '0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59,60,61,62,63,64,');
var [a65, b65_1, b65_2, b65_3, b65_4, b65_5, b65_6, b65_7, b65_8, b65_9, b65_10, b65_11, b65_12, b65_13, b65_14, b65_15, b65_16, b65_17, b65_18, b65_19, b65_20, b65_21, b65_22, b65_23, b65_24, b65_25, b65_26, b65_27, b65_28, b65_29, b65_30, b65_31, b65_32, b65_33, b65_34, b65_35, b65_36, b65_37, b65_38, b65_39, b65_40, b65_41, b65_42, b65_43, b65_44, b65_45, b65_46, b65_47, b65_48, b65_49, b65_50, b65_51, b65_52, b65_53, b65_54, b65_55, b65_56, b65_57, b65_58, b65_59, b65_60, b65_61, b65_62, b65_63, b65_64, ...rest65] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 63, 64, 65, 66];
check(a65, 0);
check(b65_64, 64);
check(rest65.join(), '65,66');
var {p0: c65_0, p1: c65_1, p2: c65_2, p3: c65_3, p4: c65_4, p5: c65_5, p6: c65_6, p7: c65_7, p8: c65_8, p9: c65_9, p10: c65_10, p11: c65_11, p12: c65_12, p13: c65_13, p14: c65_14, p15: c65_15, p16: c65_16, p17: c65_17, p18: c65_18, p19: c65_19, p20: c65_20, p21: c65_21, p22: c65_22, p23: c65_23, p24: c65_24, p25: c65_25, p26: c65_26, p27: c65_27, p28: c65_28, p29: c65_29, p30: c65_30, p31: c65_31, p32: c65_32, p33: c65_33, p34: c65_34, p35: c65_35, p36: c65_36, p37: c65_37, p38: c65_38, p39: c65_39, p40: c65_40, p41: c65_41, p42: c65_42, p43: c65_43, p44: c65_44, p45: c65_45, p46: c65_46, p47: c65_47, p48: c65_48, p49: c65_49, p50: c65_50, p51: c65_51, p52: c65_52, p53: c65_53, p54: c65_54, p55: c65_55, p56: c65_56, p57: c65_57, p58: c65_58, p59: c65_59, p60: c65_60, p61: c65_61, p62: c65_62, p63: c65_63, p64: c65_64, ...objrest65} = {p0: 0, p1: 1, p2: 2, p3: 3, p4: 4, p5: 5, p6: 6, p7: 7, p8: 8, p9: 9, p10: 10, p11: 11, p12: 12, p13: 13, p14: 14, p15: 15, p16: 16, p17: 17, p18: 18, p19: 19, p20: 20, p21: 21, p22: 22, p23: 23, p24: 24, p25: 25, p26: 26, p27: 27, p28: 28, p29: 29, p30: 30, p31: 31, p32: 32, p33: 33, p34: 34, p35: 35, p36: 36, p37: 37, p38: 38, p39: 39, p40: 40, p41: 41, p42: 42, p43: 43, p44: 44, p45: 45, p46: 46, p47: 47, p48: 48, p49: 49, p50: 50, p51: 51, p52: 52, p53: 53, p54: 54, p55: 55, p56: 56, p57: 57, p58: 58, p59: 59, p60: 60, p61: 61, p62: 62, p63: 63, p64: 64, p65: 65};
check(c65_64, 64);
check(objrest65.p65, 65);
class List65 {
    p0() { return 0; }
    p1() { return 1; }
    p2() { return 2; }
    p3() { return 3; }
    p4() { return 4; }
    p5() { return 5; }
    p6() { return 6; }
    p7() { return 7; }
    p8() { return 8; }
    p9() { return 9; }
    p10() { return 10; }
    p11() { return 11; }
    p12() { return 12; }
    p13() { return 13; }
    p14() { return 14; }
    p15() { return 15; }
    p16() { return 16; }
    p17() { return 17; }
    p18() { return 18; }
    p19() { return 19; }
    p20() { return 20; }
    p21() { return 21; }
    p22() { return 22; }
    p23() { return 23; }
    p24() { return 24; }
    p25() { return 25; }
    p26() { return 26; }
    p27() { return 27; }
    p28() { return 28; }
    p29() { return 29; }
    p30() { return 30; }
    p31() { return 31; }
    p32() { return 32; }
    p33() { return 33; }
    p34() { return 34; }
    p35() { return 35; }
    p36() { return 36; }
    p37() { return 37; }
    p38() { return 38; }
    p39() { return 39; }
    p40() { return 40; }
    p41() { return 41; }
    p42() { return 42; }
    p43() { return 43; }
    p44() { return 44; }
    p45() { return 45; }
    p46() { return 46; }
    p47() { return 47; }
    p48() { return 48; }
    p49() { return 49; }
    p50() { return 50; }
    p51() { return 51; }
    p52() { return 52; }
    p53() { return 53; }
    p54() { return 54; }
    p55() { return 55; }
    p56() { return 56; }
    p57() { return 57; }
    p58() { return 58; }
    p59() { return 59; }
    p60() { return 60; }
    p61() { return 61; }
    p62() { return 62; }
    p63() { return 63; }
    p64() { return 64; }
}
check(new List65().p64(), 64);
// A sequence as an arrow result, destructuring default, and nested template.
check(((x) => (item(x), item(x + 1)))(2), 3);
var [first = (item(7), item(8)), ...tail] = [];
check(first, 8);
check(tail.length, 0);
check(`a${`b${1}c${2}`}d${3}e`, 'ab1c2d3e');
function tagged(raw, a, b, c, d, e) {
    check(raw.length, 6);
    check(raw.raw[0], '\\n');
    check(raw[0], '\n');
    return a + b + c + d + e;
}
check(tagged`\n${1}a${2}b${3}c${4}d${5}e`, 15);
print('arena list growth ok');
