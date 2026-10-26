function eq(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' != ' + expected);
}
// Deleting or hiding a later descriptor during a getter must not leave a
// stale slot visible. Non-enumerable descriptors are skipped before Get.
var changing = {}, changed = {}, reads = 0;
Object.defineProperty(changing, 'first', { enumerable: true, get: function () {
    delete changing.removed;
    Object.defineProperty(changing, 'hidden', {
        get: function () { throw new Error('hidden descriptor read'); }, configurable: true, enumerable: false
    });
    reads++; return { value: 31, enumerable: true };
}});
changing.removed = { value: 32 };
changing.hidden = { value: 33 };
Object.defineProperties(changed, changing);
eq(reads, 1); eq(changed.first, 31);
eq(changed.removed, undefined); eq(changed.hidden, undefined);

print('descriptor mutation ok');
