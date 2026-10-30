function check(value, label) { if (!value) throw new Error(label); }

// ECMA-402 formatting in the default locale (en-US outside the CLI's
// `run`, docs/intl.md).
check((1234).toLocaleString() === '1,234', 'default formatting');
check((-0.5).toLocaleString() === '-0.5', 'negative fraction');
check(NaN.toLocaleString() === 'NaN', 'NaN');
check(Object.getOwnPropertyDescriptor(Number.prototype, 'toLocaleString').enumerable === false, 'own non-enumerable');
check(Number.prototype.toLocaleString.length === 0, 'length');
var threw = false;
try { Number.prototype.toLocaleString.call('1'); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'non-number receiver throws TypeError');
