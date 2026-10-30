function check(value, label) { if (!value) throw new Error(label); }
function cb() {}

var reduceError = null;
try { [].reduce(cb); } catch (error) { reduceError = error; }
check(reduceError instanceof TypeError, 'reduce of empty array throws TypeError');

var reduceRightError = null;
try { [].reduceRight(cb); } catch (error) { reduceRightError = error; }
check(reduceRightError instanceof TypeError, 'reduceRight of empty array throws TypeError');

check([].reduce(cb, 7) === 7, 'reduce of empty array with initial value returns it');
check([1, 2, 3].reduce(function (a, b) { return a + b; }) === 6, 'reduce without initial value folds');
