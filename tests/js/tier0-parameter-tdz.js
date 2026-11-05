function caught(callback) {
    try { callback(); return false; }
    catch (e) { return e instanceof ReferenceError; }
}
// The child stays native even at infinity. Its fixed free binding must keep
// the parameter TDZ guard while its interpreted parent initializes defaults.
function defaults(a = function () { var nativeOnly = /native/; return b; }, b = caught(a)) {
    return b;
}
function interpretedDefaults(a = function () { return b; }, b = caught(a)) {
    return b;
}
for (var i = 0; i < 3; i++) {
    if (!defaults() || !interpretedDefaults()) throw new Error('parameter TDZ across tiers');
}
print('tier0 parameter tdz ok');
