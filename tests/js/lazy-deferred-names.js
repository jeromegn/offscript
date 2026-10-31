// A lazy body must not make an earlier map-local key canonical on first call.
var leftKey = 'left_'.repeat(15), rightKey = 'right_'.repeat(13);
var globalKey = 'global_'.repeat(12), literalKey = 'literal_'.repeat(10);
var object = {}, other = {};
var hiddenKey = '$__fs_class_field_' + 'q'.repeat(80) + '-1_0';
other[hiddenKey] = 'hidden';
var containsKey = 'contains_'.repeat(9);
var privateKey = 'private_'.repeat(10);
object[containsKey] = 19;
other[privateKey] = 'ordinary';
object[leftKey] = 3;
object[rightKey] = 7;
other[literalKey] = 'existing';
globalThis[globalKey] = 11;
function left(value) { return value.left_left_left_left_left_left_left_left_left_left_left_left_left_left_left_; }
function right(value) { return value.right_right_right_right_right_right_right_right_right_right_right_right_right_; }
function globalRead() { return global_global_global_global_global_global_global_global_global_global_global_global_; }
function change(value) { value.left_left_left_left_left_left_left_left_left_left_left_left_left_left_left_ += 2; return value.left_left_left_left_left_left_left_left_left_left_left_left_left_left_left_; }
function literal() { return { literal_literal_literal_literal_literal_literal_literal_literal_literal_literal_: 'new' }; }
function remove(value) { return delete value.right_right_right_right_right_right_right_right_right_right_right_right_right_; }
function contains(value) { return 'contains_contains_contains_contains_contains_contains_contains_contains_contains_' in value; }
function privateRead() {
    class Owned {
        #private_private_private_private_private_private_private_private_private_private_() { return 23; }
        read() { return this.#private_private_private_private_private_private_private_private_private_private_(); }
    }
    return new Owned().read();
}
function computedField() {
    class qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq { ['x'] = 29; }
    return new qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq().x;
}
function check(condition, message) { if (!condition) throw new Error(message); }
check(right(object) === 7 && left(object) === 3, 'first batch order');
check(globalRead() === 11 && globalThis[globalKey] === 11, 'global binding name');
check(contains(object) && object[containsKey] === 19, 'literal in key');
check(privateRead() === 23 && other[privateKey] === 'ordinary', 'owned private method name');
check(computedField() === 29 && other[hiddenKey] === 'hidden', 'computed field hidden binding');
check(change(object) === 5 && object[leftKey] === 5, 'mutated named property');
var fresh = literal();
check(fresh[literalKey] === 'new' && other[literalKey] === 'existing', 'literal key');
check(Object.keys(fresh)[0] === literalKey, 'literal key reflection');
check(remove(object) && !Object.prototype.hasOwnProperty.call(object, rightKey), 'delete key');
check(Object.keys(object).join() === containsKey + ',' + leftKey, 'map key order');
print('ok');
