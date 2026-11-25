function equal(actual, expected) {
    if (actual !== expected) throw new Error(actual + ' !== ' + expected);
}

let Map = 'lexical';
equal(Map, 'lexical');
equal(typeof globalThis.Map, 'function');

function makeCounter(initial) {
    let value = initial;
    return function (step) {
        {
            let value = step;
            equal(value, step);
        }
        value += step;
        return value;
    };
}

const first = makeCounter(2);
const second = makeCounter(20);
equal(first(3), 5);
equal(second(7), 27);
equal(first(4), 9);

function exerciseGrowth(a, b, c, d, e, f, g, h) {
    return function (step) {
        h += step;
        return a + b + c + d + e + f + g + h;
    };
}
const grown = exerciseGrowth(1, 2, 3, 4, 5, 6, 7, 8);
equal(grown(1), 37);
equal(grown(2), 39);

// The internal private name is outside the immediate metadata key range.
class Counter {
    #value = 0;
    increment() { return ++this.#value; }
}
const privateCounter = new Counter();
equal(privateCounter.increment(), 1);
equal(privateCounter.increment(), 2);
