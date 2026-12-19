// Exercise these sites in classic and module scope. The expression result,
// stored value and binding visible to a closure must agree after each update.
function verify(ok, context) {
    if (!ok) throw new Error(context);
}
function up(value) { return value == null ? ++counter : value; }
function down(value) { return value == null ? --counter : value; }
function current() { return counter; }

let tdz = false;
try { up(); } catch (e) { tdz = e instanceof ReferenceError; }
verify(tdz, "early read");

let [counter] = [-1.5];
for (let i = 0; i < 40; ++i) {
    verify(up() === -0.5 && current() === -0.5, "increment");
    verify(down() === -1.5 && current() === -1.5, "decrement");
}
counter = "4";
verify(up() === 5 && current() === 5, "numeric string");
counter = 6n;
verify(up() === 7n && down() === 6n && current() === 6n, "bigint");

let conversions = 0;
counter = {
    valueOf() {
        conversions++;
        counter = 80;
        return "12";
    }
};
verify(up() === 13 && counter === 13 && conversions === 1, "conversion");
const marker = {};
counter = {
    valueOf() {
        conversions++;
        counter = 42;
        throw marker;
    }
};
let threw = false;
try { down(); } catch (e) { threw = e === marker; }
verify(threw && counter === 42 && conversions === 2, "throw");
verify(down() === 41 && current() === 41, "resume");
counter = NaN;
verify(Number.isNaN(up()) && Number.isNaN(current()), "NaN");
counter = Infinity;
verify(down() === Infinity && current() === Infinity, "infinity");

const [immutable] = [10];
function assignment(value) { return value == null ? ++immutable : value; }
for (let i = 0; i < 3; ++i) {
    let failed = false;
    try { assignment(); } catch (e) { failed = e instanceof TypeError; }
    verify(failed && immutable === 10, "read only");
}
console.log("ok");
