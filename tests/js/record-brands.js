// Records with the same Wasm layout are one GC type, so ref.test cannot tell
// them apart: DisposableStack and Error records, and the iterator wrappers.
function t(label, f) { try { console.log(label + ': ' + f()); } catch (e) { console.log(label + ': ' + e.name); } }
t('isError stack', function () { return Error.isError(new DisposableStack()); });
t('isError async stack', function () { return Error.isError(new AsyncDisposableStack()); });
t('isError error', function () { return Error.isError(new Error('x')); });
t('dispose on error', function () { return DisposableStack.prototype.dispose.call(new Error('x')); });
t('disposed on error', function () { return Object.getOwnPropertyDescriptor(DisposableStack.prototype, 'disposed').get.call(new TypeError('y')); });
t('use on error', function () { return DisposableStack.prototype.use.call(new Error('z'), null); });
t('stack still works', function () { var s = new DisposableStack(); var log = []; s.defer(function () { log.push('a'); }); s.dispose(); return log.join() + ' ' + s.disposed; });
t('wrapper next', function () { var it = Iterator.from({ next: function () { return { done: true }; } }); return Object.getPrototypeOf(it).next.call(it).done; });
t('wrapper on other', function () { var it = Iterator.from({ next: function () { return { done: true }; } }); return Object.getPrototypeOf(it).next.call(new Error('e')); });
t('toString stack', function () { return Object.prototype.toString.call(new DisposableStack()); });
