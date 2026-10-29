function check(value, label) { if (!value) throw new Error(label); }
var closeCalls = 0;
var close = function() { closeCalls++; throw new Error('close must not run'); };
var expected = new Error('next getter');
var getterIterator = { get next() { throw expected; }, return:close };
try { Iterator.prototype.toArray.call(getterIterator); throw new Error('next getter should throw'); }
catch (error) { check(error === expected, 'next getter completion preserved'); }
check(closeCalls === 0, 'next getter abrupt completion does not close');

expected = new Error('next call');
var callIterator = { next:function() { throw expected; }, return:close };
try { Iterator.prototype.toArray.call(callIterator); throw new Error('next call should throw'); }
catch (error) { check(error === expected, 'next call completion preserved'); }
check(closeCalls === 0, 'next call abrupt completion does not close');

var invalidIterator = { next:1, return:close };
try { Iterator.prototype.toArray.call(invalidIterator); throw new Error('non-callable next should throw'); }
catch (error) { check(error instanceof TypeError, 'non-callable next TypeError'); }
check(closeCalls === 0, 'non-callable next does not close');

var badResult = { next:function() { return null; }, return:close };
try { Iterator.prototype.toArray.call(badResult); throw new Error('non-object result should throw'); }
catch (error) { check(error instanceof TypeError, 'non-object result TypeError'); }
check(closeCalls === 0, 'non-object result does not close');

expected = new Error('done getter');
var doneIterator = { next:function() { return { get done() { throw expected; } }; }, return:close };
try { Iterator.prototype.toArray.call(doneIterator); throw new Error('done getter should throw'); }
catch (error) { check(error === expected, 'done getter completion preserved'); }
check(closeCalls === 0, 'done getter abrupt completion does not close');

expected = new Error('value getter');
var valueIterator = { next:function() { return { done:false, get value() { throw expected; } }; }, return:close };
try { Iterator.prototype.toArray.call(valueIterator); throw new Error('value getter should throw'); }
catch (error) { check(error === expected, 'value getter completion preserved'); }
check(closeCalls === 0, 'value getter abrupt completion does not close');

var completed = 0;
var inherited = Object.create({ next:function() { return completed++ < 2 ? { done:false, value:completed } : { done:true }; } });
check(Iterator.prototype.toArray.call(inherited).join(',') === '1,2', 'plain and inherited iterator protocol');
print('iterator toArray abrupt semantics ok');
