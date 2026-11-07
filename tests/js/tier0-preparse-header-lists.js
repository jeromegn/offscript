// Cross the temporary-header limit with captured parameters and declarations.
function headers(p0,p1,p2,p3,p4,p5,p6,p7,p8,p9,p10,p11,p12,p13,p14,p15,p16,p17,p18,p19,p20,p21,p22,p23,p24,p25,p26,p27,p28,p29,p30,p31,p32) {
    var v0 = p0,v1 = p1,v2 = p2,v3 = p3,v4 = p4,v5 = p5,v6 = p6,v7 = p7,v8 = p8,v9 = p9,v10 = p10,v11 = p11,v12 = p12,v13 = p13,v14 = p14,v15 = p15,v16 = p16,v17 = p17,v18 = p18,v19 = p19,v20 = p20,v21 = p21,v22 = p22,v23 = p23,v24 = p24,v25 = p25,v26 = p26,v27 = p27,v28 = p28,v29 = p29,v30 = p30,v31 = p31,v32 = p32;
    return () => p0 + p16 + p32 + v0 + v16 + v32;
}
function defaults(a = headers(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32), b = (function nested(x = 4, y = x + 1) { return x + y; })()) {
    return () => a() + b;
}
function empty() { return 3; }
function single(a) { return a; }
function pair(a, b,) { return a + b; }
function rest(a, ...items) { return a + items.length; }
print(headers(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32)());
print(defaults()());
print(empty());
print(single(5));
print(pair(6, 7));
print(rest(8, 9, 10));
