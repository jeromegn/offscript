// Warm a monomorphic call chain, then change its targets and operands in
// the middle of a render. A side exit must keep the finished prefix and
// resume without repeating the conversion or storing a stale field.
function makeRenderer() {
    let scale = factor => value => value * factor;
    let price = scale(2);
    function subtotal(row) { return row.count * row.unit; }
    function total(row) { return price(subtotal(row)) + row.tax; }
    function render(rows) {
        let html = "";
        for (let i = 0; i < rows.length; i++) {
            const row = rows[i];
            html += "<p>" + row.name + "=" + total(row) + "</p>";
        }
        return html;
    }
    const a = { name: "a", count: 3, unit: 2, tax: 1 };
    const b = { name: "b", count: 4, unit: 5, tax: 2 };
    function warm() {
        for (let i = 0; i < 20; i++) render([a, b, a]);
    }
    function verify() {
        const before = render([a, b]);
        let calls = "";
        const inherited = { tax: 8 };
        b.name = {
            [Symbol.toPrimitive]() {
                calls += "n";
                price = scale(3);
                delete b.tax;
                Object.setPrototypeOf(b, inherited);
                return "雪";
            }
        };
        Object.defineProperty(b, "count", { get() {
            calls += "c";
            b.unit = 7;
            price = scale(5);
            return 2;
        } });
        // The call to price captures its callee before subtotal reads count.
        console.log(render([a, b, a]), calls);
        console.log(before);
        const bad = { name: "bad", count: 1, unit: 1, get tax() {
            calls += "t";
            throw new RangeError();
        } };
        try { render([a, b, bad]); } catch (e) { console.log(e.name, calls); }
        console.log(render([a]));
    }
    return { warm, verify };
}

const renderer = makeRenderer();
if (typeof prepareRenderTest === "function") prepareRenderTest(renderer);
else {
    renderer.warm();
    renderer.verify();
}
