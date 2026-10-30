function check(value, label) { if (!value) throw new Error(label); }

check('abc'.normalize() === 'abc', 'default form on ASCII');
check(''.normalize('NFD') === '', 'empty string');
check('abc'.normalize('NFKC') === 'abc', 'NFKC on ASCII');
check(String.prototype.normalize.length === 0, 'length');
check(String.prototype.normalize.name === 'normalize', 'name');
var threw = false;
try { 'a'.normalize('nfc'); } catch (error) { threw = error instanceof RangeError; }
check(threw, 'invalid form throws RangeError');
threw = false;
try { 'a'.normalize(null); } catch (error) { threw = error instanceof RangeError; }
check(threw, 'null form is not a valid form');
var order = [];
var receiver = { toString: function () { order.push('this'); return 'a'; } };
var formValue = { toString: function () { order.push('form'); return 'NFQ'; } };
threw = false;
try { String.prototype.normalize.call(receiver, formValue); } catch (error) { threw = error instanceof RangeError; }
check(threw && order.join() === 'this,form', 'receiver converted before the form');
threw = false;
try { new String.prototype.normalize(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'normalize is not a constructor');
threw = false;
try { 'café'.normalize(); } catch (error) { threw = error instanceof TypeError; }
check(threw, 'non-ASCII text is reported as unavailable, not returned unnormalized');
