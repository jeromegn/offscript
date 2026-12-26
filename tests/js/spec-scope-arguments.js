// In sloppy code, declaring the name as a var leaves the arguments object intact.
function product(o) {
    var arguments;
    if (arguments) return o.x * o.y;
    return o.x;
}
const point = {x: 6, y: 4};
let sum = 0;
for (let i = 0; i < 10000; ++i) sum += product(point);
print(sum);
