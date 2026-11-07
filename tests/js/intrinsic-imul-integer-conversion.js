function checkImul(actual, expected) {
    if (actual !== expected) throw new Error('imul integer conversion');
}
checkImul(Math.imul(0xffffffff, 5), -5);
checkImul(Math.imul(4294967299, 7), 21);
checkImul(Math.imul(Infinity, 7), 0);
checkImul(Math.imul(NaN, 7), 0);
checkImul(Math.imul(-0, 7), 0);
var imulOrder = '';
checkImul(Math.imul(
    {valueOf: function () { imulOrder += 'a'; return 3; }},
    {valueOf: function () { imulOrder += 'b'; return 7; }}), 21);
if (imulOrder !== 'ab') throw new Error('imul coercion order');
