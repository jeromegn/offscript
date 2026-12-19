// Warm the same branch sites across literal, flat, and non-string inputs.
// Replacing an existing data property need not change the receiver's shape.
function check(ok, why) {
    if (!ok) throw new Error(why);
}
const pattern = /[<>&]/;
function clean(text) {
    if (text.length === 0 || pattern.test(text) === false) return text;
    return 'matched';
}
function truthy(rx, text) {
    if (rx.test(text)) return 'yes';
    return 'no';
}
function positive(text) {
    if (pattern.test(text)) return text;
    return 'no';
}
function negative(text) {
    if (!pattern.test(text)) return text;
    return 'no';
}
const high = /[a-z]/;
const white = /[\s]/;
function space(text) {
    if (white.test(text)) return 'yes';
    return 'no';
}
const changing = /[xy]/;
function altered(text) {
    if (changing.test(text)) return 'yes';
    return 'no';
}
function exercise() {
    for (let i = 0; i < 80; i++) {
        check(clean('plain') === 'plain', 'cached literal');
        check(clean('x&') === 'matched', 'positive literal');
        check(clean('alpha' + i) === 'alpha' + i, 'flat');
        check(clean('π🚲') === 'π🚲' && clean('雪<') === 'matched', 'wide');
        check(truthy(high, 'STALE') === 'no' && truthy(high, 'OKe') === 'yes', 'high half');
        check(space('alpha') === 'no' && space('\u00a0') === 'yes', 'non-ASCII class');
        check(altered('quiet') === 'no' && altered('x') === 'yes', 'original matcher');
        check(positive('x&') === 'x&' && negative('safe') === 'safe', 'return input');
        check(positive('safe') === 'no' && negative('x&') === 'no', 'fall through');
    }
    changing.compile('[q]');
    check(altered('quiet') === 'yes' && altered('x') === 'no', 'matcher changed in place');
    const original = RegExp.prototype.test;
    const exec = RegExp.prototype.exec;
    let calls = 0;
    RegExp.prototype.test = function () { calls++; return 0; };
    check(clean('plain') === 'matched', 'zero is not boolean false');
    check(clean('') === '', 'empty short circuit');
    check(truthy(high, 'a') === 'no', 'custom falsey test');
    check(calls === 2, 'custom test count');
    RegExp.prototype.test = original;
    RegExp.prototype.exec = function () { return {}; };
    check(clean('plain') === 'matched', 'overwritten exec');
    RegExp.prototype.exec = exec;
    check(clean('plain') === 'plain', 'restored');
    pattern.lastIndex = {valueOf() { calls++; return 0; }};
    check(clean('plain') === 'plain' && calls === 3, 'lastIndex conversion');
    pattern.lastIndex = 0;
    const value = {get length() { calls++; return 1; }, toString() { calls++; return 'x&'; }};
    check(clean(value) === 'matched' && calls === 5, 'subject conversion');
    const inherited = Object.create(RegExp.prototype);
    Object.defineProperty(inherited, 'test', {get() { calls++; return () => true; }});
    Object.setPrototypeOf(pattern, inherited);
    check(clean('plain') === 'matched' && calls === 6, 'prototype replacement');
    Object.setPrototypeOf(pattern, RegExp.prototype);
    check(clean('plain') === 'plain', 'restored prototype');
    pattern.compile('[p]');
    check(clean('plain') === 'matched' && clean('x&') === 'x&', 'changed matcher');
    high.compile('[A-Z]', 'g');
    check(truthy(high, 'STALE') === 'yes' && high.lastIndex === 1, 'changed flags');
    console.log('regexp predicates ok');
}
exercise();
