// Both loop edges and exception handlers must land on complete instructions.
// With-bound names also exercise their name and register relocations.
function run(object, count) {
    let total = 0;
    with (object) {
        for (let i = 0; i < count; ++i) {
            try {
                if (i === 1) throw x;
                x += 2;
                total += x;
            } catch (value) {
                total += value * 10;
                delete object.removable;
            }
        }
    }
    return [total, object.x, "removable" in object].join("/");
}
function factory(x) {
    return function () {
        const child = { __proto__: { x }, removable: true };
        delete child.removable;
        return child.x + (0 in [...[], ,]);
    };
}
console.log(run({ x: 1, removable: 1 }, 4));
console.log(factory(17)(), factory(23)());
