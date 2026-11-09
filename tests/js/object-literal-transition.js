function check(value, message) {
    if (!value) throw new Error('object-literal-transition: ' + message);
}

var setterCalls = 0;
var inherited = {set alpha(value) { setterCalls++; }};
for (var i = 0; i < 200; i++) {
    // Reuse the same prefix, branch from it, then overwrite earlier slots.
    var first = {alpha: i, beta: i + 1, gamma: i + 2};
    var branch = {alpha: i, delta: i + 3};
    var duplicate = {alpha: -1, beta: -2, alpha: i, gamma: i + 2, beta: i + 1};
    check(first.alpha === i && first.beta === i + 1 && first.gamma === i + 2, 'repeated prefix');
    check(branch.delta === i + 3 && branch.beta === undefined, 'branch');
    check(duplicate.alpha === i && duplicate.beta === i + 1, 'duplicate values');
    check(Object.keys(duplicate).join(',') === 'alpha,beta,gamma', 'duplicate order');
    first.beta = -3;
    check(duplicate.beta === i + 1, 'independent values');
    var own = {__proto__: inherited, alpha: i, beta: i + 1};
    check(own.alpha === i && Object.hasOwn(own, 'alpha'), 'own definition');

    // Accessor attributes cannot be mistaken for an ordinary data transition.
    var getter = {get alpha() { return -1; }, beta: 2};
    var replaced = {get alpha() { return -1; }, beta: 2, alpha: i};
    check(getter.alpha === -1 && replaced.alpha === i, 'accessor replacement');
    var descriptor = Object.getOwnPropertyDescriptor(replaced, 'alpha');
    check(descriptor.value === i && descriptor.writable && descriptor.enumerable && descriptor.configurable,
          'replacement attributes');

    delete branch.alpha;
    branch.alpha = i + 4;
    check(Object.keys(branch).join(',') === 'delta,alpha' && branch.alpha === i + 4, 'delete and re-add');
    Object.freeze(first);
    check(first.alpha === i && Object.isFrozen(first), 'integrity transition');
}
check(setterCalls === 0, 'inherited setter');
print('object literal transitions ok');
