// An arrow function default in an assignment pattern or an arrow parameter
// pattern takes the name of its target binding.
function check(value, label) { if (!value) throw new Error(label); }
var arrow;
[arrow = () => {}] = [];
check(arrow.name === 'arrow', 'assignment pattern default: ' + arrow.name);
var fromParam = null;
var f = ([param = () => {}]) => { fromParam = param; };
f([]);
check(fromParam.name === 'param', 'arrow parameter default: ' + fromParam.name);
var objTarget;
({ value: objTarget = () => {} } = {});
check(objTarget.name === 'objTarget', 'object assignment default: ' + objTarget.name);
