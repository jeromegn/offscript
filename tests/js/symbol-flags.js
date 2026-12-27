// Properties named by a module's own symbols, read and updated in promoted
// code (src/symbol_flags.rs). tests/cli.rs runs this tiered as a module, with
// OFFSCRIPT_SYMBOL_FLAGS on and off.
'use strict'; // js_regressions runs this file as a script.
function same(actual, expected, label) {
    if (!Object.is(actual, expected)) throw new Error(label + ': expected ' + String(expected) + ', got ' + String(actual));
}
function failure(run) {
    try { return 'returned ' + String(run()); } catch (error) { return error.name; }
}

let trace = '';
function touch(value, name) { trace += name; return value; }

// Compiled while the constants are still uninitialized.
function earlyTest(state) { return (state[kState] & kLate) !== 0; }
function earlySet(state) { state[kState] |= kLate; return state[kState]; }
// A mask of several constants names the first uninitialized one in source order.
function earlyPair(state) { return state[kState] & (kFirst | kSecond); }
function earlyBackward(state) { return (state[kState] & (kSecond | kFirst)) === 0; }
function earlyUpdate(state) { return state[kState] |= kFirst | kSecond; }
function missing(run) {
    try { return String(run({ [kState]: 4 })); } catch (error) { return error.name + ' ' + /k[A-Z]\w+/.exec(error.message)[0]; }
}
function earlyMasks(expected) {
    for (let i = 0; i < 6; i++) same([earlyPair, earlyBackward, earlyUpdate].map(missing).join(), expected, 'early masks');
}

const kOther = Symbol('other'), kState = Symbol('state');
const kShared = Symbol.for('offscript.symbol-flags');
{
    // The read and its effects come before the mask's check, the store after.
    const state = { [kState]: 1 };
    const observed = { get [kState]() { return touch(1, 'g'); }, set [kState](value) { trace += 's'; } };
    for (let i = 0; i < 6; i++) {
        same(failure(() => earlyTest(state)), 'ReferenceError', 'early test');
        same(failure(() => earlySet(state)), 'ReferenceError', 'early update');
        same(failure(() => earlyTest(observed)), 'ReferenceError', 'early getter');
        same(failure(() => earlySet(observed)), 'ReferenceError', 'early setter');
    }
    same(state[kState], 1, 'early state');
    same(trace, 'g'.repeat(12), 'early reads');
}
earlyMasks('ReferenceError kFirst,ReferenceError kSecond,ReferenceError kFirst');
const kFirst = 1 << 0;
earlyMasks('ReferenceError kSecond,ReferenceError kSecond,ReferenceError kSecond');
const kSecond = 1 << 1;
earlyMasks('0,true,7');
const kLate = 1 << 4;
const kOne = 1 << 0, kTwo = 1 << 1, kHigh = 1 << 31, kFraction = 2.75;

function test(state) { return (state[kState] & kTwo) !== 0; }
function clear(state) { return (state[kState] & (kOne | kTwo)) === 0; }
function exactly(state) { return (state[kState] & (kOne | kTwo | kLate)) == kOne; }
function differs(state) { return (state[kState] & (kOne | kTwo | kLate)) != kOne; }
function branch(state) { if (state[kState] & kTwo) return 'yes'; return 'no'; }
function value(state) { return state[kState] & -1; }
function read(state) { return state[kState]; }
function shared(state) { state[kShared] |= 6; return (state[kShared] & 4) !== 0; }
function set(state) { return state[kState] |= kTwo; }
function unset(state) { return state[kState] &= ~kTwo; }
function toggle(state) { return state[kState] ^= kTwo; }
function high(state) { return state[kState] |= kHigh; }
function fraction(state) { return state[kState] |= kFraction; }
function once(state) { touch(state, 'r')[kState] |= kTwo; return (touch(state, 't')[kState] & kTwo) !== 0; }
function shadowed(state, kState) { state[kState] |= kTwo; return state[kState] & kTwo; }
function shadowedMask(state, kOne) { return state[kState] & (kOne | kTwo); }
function blockMask(state) { { const kTwo = 8; state[kState] |= kOne | kTwo; } return state[kState] & (kOne | kTwo); }
function interrupted(state, run) {
    const before = (state[kState] & kTwo) !== 0;
    run(state);
    state[kState] |= kOne;
    return before + ',' + String(state[kState]) + ',' + ((state[kState] & kTwo) !== 0);
}
function* generated(state) { yield (state[kState] & kTwo) !== 0; state[kState] |= kTwo; yield state[kState] & (yield kOne); }
async function waited(state) { (await state)[kState] |= kTwo; return ((await state)[kState] & kTwo) !== 0; }

const data = (value, writable = true, configurable = true) => ({ value, writable, enumerable: true, configurable });
class Base { get [kState]() { return touch(this.flags, 'G'); } set [kState](value) { trace += 'S'; this.flags = value; } }
class Derived extends Base { constructor() { super(); this.flags = 4; } }

for (let i = 0; i < 100; i++) {
    let state = { [kOther]: 'x', [kState]: 5 };
    same(test(state), false, 'test');
    same(clear(state), false, 'clear');
    same(exactly(state), true, 'exactly');
    same(differs(state), false, 'differs');
    same(set(state), 7, 'set');
    same(test(state) + branch(state), 'trueyes', 'set test');
    same(set(state), 7, 'set again');
    same(unset(state), 5, 'unset');
    same(toggle(state) + toggle(state), 12, 'toggle');
    same(high(state), -2147483643, 'high');
    same(value(state), -2147483643, 'signed');
    same(state[kOther], 'x', 'other symbol');
    same(shared({ [kShared]: 1 }), true, 'registered symbol');
    same(shadowed({ name: 1 }, 'name'), 2, 'parameter');
    same(shadowedMask({ [kState]: 13 }, 4), 4, 'mask parameter');
    same(blockMask(state = { [kState]: 2 }) + ',' + state[kState], '3,11', 'mask in a block');

    // Conversions of the old value.
    for (const [old, bits] of [[-0, 0], [2 ** 31, -2147483648], [2 ** 32 + 1, 1], [-1.5, -1], [NaN, 0], [-Infinity, 0],
        [2 ** 70, 0], ['3', 3], ['x', 0], [null, 0], [undefined, 0], [true, 1], [{ valueOf: () => 9 }, 9]]) {
        const label = 'old ' + String(old);
        same(value({ [kState]: old }), bits, label);
        same(read({ [kState]: old }), old, label);
        same(test({ [kState]: old }), (bits & 2) !== 0, label);
        same(set({ [kState]: old }), bits | 2, label);
        same(unset({ [kState]: old }), bits & ~2, label);
        same(toggle({ [kState]: old }), bits ^ 2, label);
        same(fraction({ [kState]: old }), bits | 2, label);
    }
    for (const run of [test, branch, set, unset]) {
        same(failure(() => run({ [kState]: 1n })), 'TypeError', 'BigInt');
        same(failure(() => run({ [kState]: kOther })), 'TypeError', 'Symbol');
        same(failure(() => run(null)), 'TypeError', 'null');
        same(failure(() => run(undefined)), 'TypeError', 'undefined');
    }

    // Missing and inherited.
    state = {};
    same(read(state), undefined, 'missing');
    same(set(state), 2, 'added');
    same(Object.getOwnPropertySymbols(state)[0], kState, 'added key');
    const parent = { [kState]: 5 };
    state = Object.create(parent);
    same(exactly(state) + String(set(state)), 'true7', 'inherited');
    same(parent[kState] + ',' + state[kState], '5,7', 'own copy');
    const fixed = Object.create(Object.freeze({ [kState]: 5 }));
    same(failure(() => set(fixed)), 'TypeError', 'inherited read-only');
    same(Object.getOwnPropertySymbols(fixed).length, 0, 'not added');

    // Other receivers.
    for (const make of [() => [], () => function () {}, () => new Map(), () => new Uint8Array(1), () => Promise.resolve(), () => new Date(0)]) {
        const target = make();
        target[kState] = 5;
        same(set(target), 7, 'exotic');
        same(test(target), true, 'exotic test');
    }
    same(test(1), false, 'primitive');
    same(failure(() => set('text')), 'TypeError', 'primitive store');

    // Accessors and Proxies see each operation once.
    trace = '';
    state = new Derived();
    same(set(state), 6, 'accessor');
    same(test(state), true, 'accessor test');
    same(trace, 'GSG', 'accessor calls');
    trace = '';
    const seen = [];
    const proxy = new Proxy({ [kState]: 5 }, {
        get(target, key, receiver) { seen.push('get ' + String(key)); return Reflect.get(target, key, receiver); },
        set(target, key, value, receiver) { seen.push('set ' + value); return Reflect.set(target, key, value, receiver); },
    });
    same(set(proxy), 7, 'proxy');
    same(clear(proxy), false, 'proxy test');
    same(seen.join(), 'get Symbol(state),set 7,get Symbol(state)', 'proxy traps');
    same(once({ [kState]: 0 }), true, 'one evaluation');
    same(trace, 'rt', 'receiver order');

    // Changed between two accesses of one activation.
    const change = (run) => interrupted({ [kOther]: 0, [kState]: 6 }, run);
    same(change(() => {}), 'true,7,true', 'unchanged');
    same(change((s) => { s[kState] = 8; }), 'true,9,false', 'stored');
    same(change((s) => { delete s[kState]; }), 'true,1,false', 'deleted');
    same(change((s) => { delete s[kOther]; }), 'true,7,true', 'moved');
    same(change((s) => { delete s[kState]; s[kState] = 4; }), 'true,5,false', 'added again');
    same(change((s) => { for (let n = 0; n < 9; n++) s[Symbol()] = n; }), 'true,7,true', 'grown');
    same(change((s) => { s[kState] = '2'; }), 'true,3,true', 'string');
    let stored = 2;
    same(change((s) => Object.defineProperty(s, kState, { get: () => stored, set(value) { stored = value; }, configurable: true })),
        'true,3,true', 'redefined as an accessor');
    same(failure(() => change((s) => Object.defineProperty(s, kState, data(6, false)))), 'TypeError', 'read-only');
    same(failure(() => change((s) => Object.defineProperty(s, kState, data(7, false)))), 'TypeError', 'read-only, same value');
    same(failure(() => change(Object.freeze)), 'TypeError', 'frozen');
    same(failure(() => change((s) => Object.defineProperty(s, kState, { get: () => 6 }))), 'TypeError', 'no setter');
    same(change(Object.seal), 'true,7,true', 'sealed');
    same(change(Object.preventExtensions), 'true,7,true', 'not extensible');

    const copy = { ...{ [kState]: 5 } }, original = { [kState]: 5 }, clone = Object.assign({}, original);
    set(clone);
    same(original[kState] + ',' + clone[kState] + ',' + copy[kState], '5,7,5', 'copies');
    const steps = generated({ [kState]: 1 });
    same([steps.next().value, steps.next().value, steps.next(3).value].join(), 'false,1,3', 'generator');
}

// Replacing Symbol can produce any kind of key. Compare observable conversions
// against a dynamic key going through the general property operation.
const nativeSymbol = globalThis.Symbol;
let conversions = 0;
globalThis.Symbol = (kind) => kind === 'object' ? { toString() { conversions++; return 'converted'; } } : kind === 'index' ? 1 : nativeSymbol.isConcatSpreadable;
const kObject = Symbol('object'), kIndex = Symbol('index'), kSpread = Symbol('spread');
globalThis.Symbol = nativeSymbol;
function dynamicKey(state, key) { state[key] |= kTwo; return (state[key] & kTwo) !== 0; }
function objectKey(state) { state[kObject] |= kTwo; return (state[kObject] & kTwo) !== 0; }
function objectUpdate(state) { return state[kObject] |= kTwo; }
function indexKey(state) { state[kIndex] ^= kTwo; return state[kIndex] & (kOne | kTwo); }
function spread(state) { state[kSpread] ^= kOne; return [].concat(state).length; }
for (let i = 0; i < 20; i++) {
    conversions = 0;
    same(dynamicKey({ converted: 1 }, kObject), true, 'dynamic key');
    const expected = conversions;
    conversions = 0;
    const state = { converted: 1 };
    same(objectKey(state) + ',' + state.converted + ',' + conversions, 'true,3,' + expected, 'object key');
    same(failure(() => objectUpdate(null)) + conversions, 'TypeError' + expected, 'object key of null');
    const list = [4, 1];
    same(indexKey(list) + ',' + list, '3,4,3', 'index key');
    const spreadable = { length: 2, 0: 'a', 1: 'b', [kSpread]: 0 };
    same([spread(spreadable), spread(spreadable)].join(), '2,1', 'well-known symbol');
}

let results = '';
for (let i = 0; i < 6; i++) results += String(earlyTest({ [kState]: 16 })) + earlySet({ [kState]: 1 });
same(results, 'true17'.repeat(6), 'initialized');
(async () => {
    for (let i = 0; i < 20; i++) same(await waited({ [kState]: 1 }), true, 'async');
    console.log('ok');
})().catch(error => console.log(String(error)));
