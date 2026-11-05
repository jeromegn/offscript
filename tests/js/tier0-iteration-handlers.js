function eq(actual, expected) {
    if (actual !== expected) throw new Error('expected ' + expected + ', got ' + actual);
}
var trace = '';
function iterable(fault, closeFault) {
    var i = 0;
    var result = {};
    result[Symbol.iterator] = function () {
        trace += 'I';
        return {
            next: function () {
                trace += 'N';
                if (fault === 'next') throw 'next';
                return {
                    get done() { if (fault === 'done') throw 'done'; return i >= 3; },
                    get value() { if (fault === 'value') throw 'value'; return ++i; }
                };
            },
            return: function () { trace += 'C'; if (closeFault) throw 'close'; return {}; }
        };
    };
    return result;
}
function exits(mode, closeFault) {
    try {
        for (let value of iterable('', closeFault)) {
            trace += value;
            if (mode === 'break') break;
            if (mode === 'return') return 'return';
            if (mode === 'throw') throw 'body';
            continue;
        }
        return 'normal';
    } catch (e) { return e; }
}
function stepFault(fault) {
    try { for (var value of iterable(fault, false)) {} }
    catch (e) { return e; }
}
function labels() {
    var out = '';
    outer: for (let x of [1, 2]) {
        for (let y of iterable('', false)) {
            out += x + ':' + y + ',';
            if (x === 1) continue outer;
            break outer;
        }
    }
    return out;
}
function captures() {
    var saved = [];
    for (const x of [3, 4, 5]) saved.push(function () { return x; });
    return saved[0]() + saved[1]() + saved[2]();
}
function nativeThrow() { var nativeOnly = /native/; throw 'native'; }
function completion(mode) {
    try {
        try {
            if (mode === 0) return 'initial';
            if (mode === 1) throw 'initial';
            nativeThrow();
        } catch (e) { trace += e; return 'caught'; }
        finally {
            trace += 'F';
            if (mode === 0) return 'override';
            if (mode === 1) throw 'override';
        }
    } catch (e) { return e; }
}
function finallyBranches() {
    var out = '';
    outer: for (var i = 0; i < 3; i++) {
        try {
            try { if (i === 0) continue outer; break outer; }
            finally { out += 'i'; }
        } finally { out += i; }
    }
    return out;
}
function nestedFinally() {
    try { return 1; }
    finally { try { throw 2; } finally { return 3; } }
}
function finallyLoopContext() {
    var count = 0;
    while (count < 3) {
        try { while (true) { count++; return 'wrong'; } }
        finally { break; }
    }
    return count;
}
function catchVar() {
    var e = 'outer';
    try { throw 'caught'; }
    catch (e) { var e = 'inner'; return e; }
}
function catchPatternVar() {
    var e = 'outer';
    try { throw 'caught'; }
    catch (e) { var [e] = ['pattern']; return e; }
}
function catchFinallyVar() {
    var e = 'outer';
    try { try { throw 'caught'; } catch (e) { return e; } }
    finally { var e = 'finally'; eq(e, 'finally'); }
}
for (var round = 0; round < 3; round++) {
    trace = ''; eq(exits('break', false), 'normal'); eq(trace, 'IN1C');
    trace = ''; eq(exits('return', false), 'return'); eq(trace, 'IN1C');
    trace = ''; eq(exits('throw', true), 'body'); eq(trace, 'IN1C');
    trace = ''; eq(exits('return', true), 'close'); eq(trace, 'IN1C');
    trace = ''; eq(exits('all', false), 'normal'); eq(trace, 'IN1N2N3N');
    trace = ''; eq(stepFault('next'), 'next'); eq(trace, 'IN');
    trace = ''; eq(stepFault('done'), 'done'); eq(trace, 'IN');
    trace = ''; eq(stepFault('value'), 'value'); eq(trace, 'IN');
    trace = ''; eq(labels(), '1:1,2:1,'); eq(trace, 'INCINC');
    eq(captures(), 12);
    trace = ''; eq(completion(0), 'override'); eq(trace, 'F');
    trace = ''; eq(completion(1), 'override'); eq(trace, 'initialF');
    trace = ''; eq(completion(2), 'caught'); eq(trace, 'nativeF');
    eq(catchVar(), 'inner'); eq(catchPatternVar(), 'pattern'); eq(catchFinallyVar(), 'caught');
    eq(finallyBranches(), 'i0i1'); eq(nestedFinally(), 3); eq(finallyLoopContext(), 1);
}
print('tier0 iteration handlers ok');
