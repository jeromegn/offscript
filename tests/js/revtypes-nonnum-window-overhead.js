// Reproduces +8.5% tier-0 instruction overhead on non-numeric functions that
// enter the 64-call feedback window (290 calls at FERROSCRIPT_TIER_THRESHOLD=300,
// never promoting): PARAM_FEEDBACK_OPEN forces calls 236..290 off direct_call /
// register_return / leaf_reads into fs_tier0_run + fs_tier0_record_params.

function f0(a, b, c) { return a.x; }
function f1(a, b, c) { return a.x; }
function f2(a, b, c) { return a.x; }
function f3(a, b, c) { return a.x; }
function f4(a, b, c) { return a.x; }
function f5(a, b, c) { return a.x; }
function f6(a, b, c) { return a.x; }
function f7(a, b, c) { return a.x; }
function f8(a, b, c) { return a.x; }
function f9(a, b, c) { return a.x; }
function f10(a, b, c) { return a.x; }
function f11(a, b, c) { return a.x; }
function f12(a, b, c) { return a.x; }
function f13(a, b, c) { return a.x; }
function f14(a, b, c) { return a.x; }
function f15(a, b, c) { return a.x; }
function f16(a, b, c) { return a.x; }
function f17(a, b, c) { return a.x; }
function f18(a, b, c) { return a.x; }
function f19(a, b, c) { return a.x; }
function f20(a, b, c) { return a.x; }
function f21(a, b, c) { return a.x; }
function f22(a, b, c) { return a.x; }
function f23(a, b, c) { return a.x; }
function f24(a, b, c) { return a.x; }
function f25(a, b, c) { return a.x; }
function f26(a, b, c) { return a.x; }
function f27(a, b, c) { return a.x; }
function f28(a, b, c) { return a.x; }
function f29(a, b, c) { return a.x; }
function f30(a, b, c) { return a.x; }
function f31(a, b, c) { return a.x; }
function f32(a, b, c) { return a.x; }
function f33(a, b, c) { return a.x; }
function f34(a, b, c) { return a.x; }
function f35(a, b, c) { return a.x; }
function f36(a, b, c) { return a.x; }
function f37(a, b, c) { return a.x; }
function f38(a, b, c) { return a.x; }
function f39(a, b, c) { return a.x; }
function f40(a, b, c) { return a.x; }
function f41(a, b, c) { return a.x; }
function f42(a, b, c) { return a.x; }
function f43(a, b, c) { return a.x; }
function f44(a, b, c) { return a.x; }
function f45(a, b, c) { return a.x; }
function f46(a, b, c) { return a.x; }
function f47(a, b, c) { return a.x; }
function f48(a, b, c) { return a.x; }
function f49(a, b, c) { return a.x; }
function f50(a, b, c) { return a.x; }
function f51(a, b, c) { return a.x; }
function f52(a, b, c) { return a.x; }
function f53(a, b, c) { return a.x; }
function f54(a, b, c) { return a.x; }
function f55(a, b, c) { return a.x; }
function f56(a, b, c) { return a.x; }
function f57(a, b, c) { return a.x; }
function f58(a, b, c) { return a.x; }
function f59(a, b, c) { return a.x; }
function f60(a, b, c) { return a.x; }
function f61(a, b, c) { return a.x; }
function f62(a, b, c) { return a.x; }
function f63(a, b, c) { return a.x; }
function f64(a, b, c) { return a.x; }
function f65(a, b, c) { return a.x; }
function f66(a, b, c) { return a.x; }
function f67(a, b, c) { return a.x; }
function f68(a, b, c) { return a.x; }
function f69(a, b, c) { return a.x; }
function f70(a, b, c) { return a.x; }
function f71(a, b, c) { return a.x; }
function f72(a, b, c) { return a.x; }
function f73(a, b, c) { return a.x; }
function f74(a, b, c) { return a.x; }
function f75(a, b, c) { return a.x; }
function f76(a, b, c) { return a.x; }
function f77(a, b, c) { return a.x; }
function f78(a, b, c) { return a.x; }
function f79(a, b, c) { return a.x; }
function f80(a, b, c) { return a.x; }
function f81(a, b, c) { return a.x; }
function f82(a, b, c) { return a.x; }
function f83(a, b, c) { return a.x; }
function f84(a, b, c) { return a.x; }
function f85(a, b, c) { return a.x; }
function f86(a, b, c) { return a.x; }
function f87(a, b, c) { return a.x; }
function f88(a, b, c) { return a.x; }
function f89(a, b, c) { return a.x; }
function f90(a, b, c) { return a.x; }
function f91(a, b, c) { return a.x; }
function f92(a, b, c) { return a.x; }
function f93(a, b, c) { return a.x; }
function f94(a, b, c) { return a.x; }
function f95(a, b, c) { return a.x; }
function f96(a, b, c) { return a.x; }
function f97(a, b, c) { return a.x; }
function f98(a, b, c) { return a.x; }
function f99(a, b, c) { return a.x; }
const o = { x: 1 };
let r = 0;
for (let t = 0; t < 290; t++) {
    r += f0(o, "s", null);
    r += f1(o, "s", null);
    r += f2(o, "s", null);
    r += f3(o, "s", null);
    r += f4(o, "s", null);
    r += f5(o, "s", null);
    r += f6(o, "s", null);
    r += f7(o, "s", null);
    r += f8(o, "s", null);
    r += f9(o, "s", null);
    r += f10(o, "s", null);
    r += f11(o, "s", null);
    r += f12(o, "s", null);
    r += f13(o, "s", null);
    r += f14(o, "s", null);
    r += f15(o, "s", null);
    r += f16(o, "s", null);
    r += f17(o, "s", null);
    r += f18(o, "s", null);
    r += f19(o, "s", null);
    r += f20(o, "s", null);
    r += f21(o, "s", null);
    r += f22(o, "s", null);
    r += f23(o, "s", null);
    r += f24(o, "s", null);
    r += f25(o, "s", null);
    r += f26(o, "s", null);
    r += f27(o, "s", null);
    r += f28(o, "s", null);
    r += f29(o, "s", null);
    r += f30(o, "s", null);
    r += f31(o, "s", null);
    r += f32(o, "s", null);
    r += f33(o, "s", null);
    r += f34(o, "s", null);
    r += f35(o, "s", null);
    r += f36(o, "s", null);
    r += f37(o, "s", null);
    r += f38(o, "s", null);
    r += f39(o, "s", null);
    r += f40(o, "s", null);
    r += f41(o, "s", null);
    r += f42(o, "s", null);
    r += f43(o, "s", null);
    r += f44(o, "s", null);
    r += f45(o, "s", null);
    r += f46(o, "s", null);
    r += f47(o, "s", null);
    r += f48(o, "s", null);
    r += f49(o, "s", null);
    r += f50(o, "s", null);
    r += f51(o, "s", null);
    r += f52(o, "s", null);
    r += f53(o, "s", null);
    r += f54(o, "s", null);
    r += f55(o, "s", null);
    r += f56(o, "s", null);
    r += f57(o, "s", null);
    r += f58(o, "s", null);
    r += f59(o, "s", null);
    r += f60(o, "s", null);
    r += f61(o, "s", null);
    r += f62(o, "s", null);
    r += f63(o, "s", null);
    r += f64(o, "s", null);
    r += f65(o, "s", null);
    r += f66(o, "s", null);
    r += f67(o, "s", null);
    r += f68(o, "s", null);
    r += f69(o, "s", null);
    r += f70(o, "s", null);
    r += f71(o, "s", null);
    r += f72(o, "s", null);
    r += f73(o, "s", null);
    r += f74(o, "s", null);
    r += f75(o, "s", null);
    r += f76(o, "s", null);
    r += f77(o, "s", null);
    r += f78(o, "s", null);
    r += f79(o, "s", null);
    r += f80(o, "s", null);
    r += f81(o, "s", null);
    r += f82(o, "s", null);
    r += f83(o, "s", null);
    r += f84(o, "s", null);
    r += f85(o, "s", null);
    r += f86(o, "s", null);
    r += f87(o, "s", null);
    r += f88(o, "s", null);
    r += f89(o, "s", null);
    r += f90(o, "s", null);
    r += f91(o, "s", null);
    r += f92(o, "s", null);
    r += f93(o, "s", null);
    r += f94(o, "s", null);
    r += f95(o, "s", null);
    r += f96(o, "s", null);
    r += f97(o, "s", null);
    r += f98(o, "s", null);
    r += f99(o, "s", null);
}
console.log(r);
