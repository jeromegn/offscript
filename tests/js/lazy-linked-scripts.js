var linkedLazyKeep = [];
(function (seed) {
    var capturedLinkedName = seed;
    function lazyLinkedClosure(a = 2) { return capturedLinkedName += a; }
    var lazyLinkedObject = { run(a) { return capturedLinkedName + a; } };
    var lazyLinkedArrow = a => capturedLinkedName * a;
    linkedLazyKeep.push(lazyLinkedClosure, lazyLinkedObject.run, lazyLinkedArrow);
})(40);
if (linkedLazyKeep[0](2) !== 42 || linkedLazyKeep[1](3) !== 45 || linkedLazyKeep[2](2) !== 84)
    throw new Error('linked captures');
if (linkedLazyKeep[0].length !== 0 || linkedLazyKeep[1].length !== 1 || linkedLazyKeep[2].length !== 1)
    throw new Error('linked arity');
if (linkedLazyKeep[0].toString() !== 'function lazyLinkedClosure(a = 2) { return capturedLinkedName += a; }')
    throw new Error('linked source');
print('linked lazy passed');
