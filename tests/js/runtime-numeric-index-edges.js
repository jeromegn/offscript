function get(receiver, key) { return receiver[+key]; }
function set(receiver, key, value) { receiver[+key] = value; }
function equal(actual, expected) {
    if (!Object.is(actual, expected)) throw new Error(String(actual) + ' != ' + String(expected));
}

const keys = [NaN, Infinity, -Infinity, 1.5, -0.5, -1, 4294967296];
const array = [11, , 33];
const typed = new Float64Array([11, NaN, 33]);
const string = ['a', '😀', 'z'].join('');
equal(get(array, -0), 11);
equal(get(array, 1), undefined);
equal(get(array, 3), undefined);
equal(get(typed, -0), 11);
equal(get(typed, 1), NaN);
equal(get(typed, 3), undefined);
equal(get(string, -0), 'a');
equal(get(string, 1), '\ud83d');
equal(get(string, 2), '\ude00');
equal(get(string, 4), undefined);
equal(get('a😀z', 2), '\ude00');

for (const key of keys) {
    for (const receiver of [array, typed, string]) equal(get(receiver, key), undefined);
    set(array, key, 44);
    equal(get(array, key), 44);
    set(typed, key, 44);
    equal(get(typed, key), undefined);
}
equal(array.length, 3);
equal(1 in array, false);
set(array, -0, 55);
set(typed, -0, 66);
equal(array[0], 55);
equal(typed[0], 66);

(function (first) {
    equal(get(arguments, -0), 11);
    equal(get(arguments, 1), undefined);
    set(arguments, -0, 22);
    equal(first, 22);
    for (const key of keys) {
        equal(get(arguments, key), undefined);
        set(arguments, key, 33);
        equal(get(arguments, key), 33);
    }
    equal(arguments.length, 1);
})(11);
