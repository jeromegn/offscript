// A native eval root and an early history offer both extend the code tables.
// Reusing the page in a fresh Store must preserve both sets of entries.
if (typeof globalThis.eval === "function") {
    const result = (0, eval)(`
        function next(x) { return x + 1; }
        class C { #value = 1; get() { return this.#value; } }
        var total = 0;
        for (let i = 0; i < 400; i++) total += new C().get() + next(i);
        total;
    `);
    if (result !== 80600) throw Error("eval table entries: " + result);
}
console.log("ok");
