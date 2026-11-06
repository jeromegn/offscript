// With forces a native script root, deferred until the entry is executed.
var deferredRootValue = 1;
with ({ value: 8 }) { deferredRootValue = value; }
function deferredRootFunction() { return deferredRootValue + 1; }
print(deferredRootFunction());
