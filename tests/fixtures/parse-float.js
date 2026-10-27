function eq(actual, expected) {
    if (actual !== expected && !(actual !== actual && expected !== expected)) throw new Error(actual + ' != ' + expected);
    if (actual === 0 && 1 / actual !== 1 / expected) throw new Error('wrong zero sign');
}
eq(Number.parseFloat, parseFloat);
eq(parseFloat(), NaN); eq(parseFloat(''), NaN); eq(parseFloat('  nope'), NaN);
eq(parseFloat('12.5tail'), 12.5); eq(parseFloat('12.e2x'), 1200); eq(parseFloat('.25e+2x'), 25);
eq(parseFloat('1e+x'), 1); eq(parseFloat('1e-'), 1); eq(parseFloat('.'), NaN);
eq(parseFloat('-0'), -0); eq(parseFloat('-0.0tail'), -0);
eq(parseFloat('Infinity!'), Infinity); eq(parseFloat('-Infinity and more'), -Infinity);
eq(parseFloat('Inf'), NaN); eq(parseFloat('Infinityx'), Infinity);
eq(parseFloat('9007199254740993'), 9007199254740992);
var trace = '';
var input = { toString: function () { trace += 'S'; return ' 3.25rest'; } };
eq(Number.parseFloat(input), 3.25); eq(trace, 'S');
var caught = false;
try { parseFloat(Symbol('s')); } catch (error) { caught = error.name === 'TypeError'; }
eq(caught, true);
eq(parseFloat.name, 'parseFloat'); eq(parseFloat.length, 1);
print('parse float ok');
