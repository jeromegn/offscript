// Use names private to this script. Relocatable units cannot encode these
// names in a renamed binding key, even when the bindings never escape.
function calculate(mode) {
    if (mode === 1) return typeof subtotalBeforeDiscount;
    if (mode === 2) adjustmentForShipping = 5;
    const subtotalBeforeDiscount = 14;
    let adjustmentForShipping = 3;
    if (mode === 3) subtotalBeforeDiscount += ++adjustmentForShipping;
    {
        const subtotalBeforeDiscount = 2;
        adjustmentForShipping *= subtotalBeforeDiscount;
    }
    return subtotalBeforeDiscount + adjustmentForShipping;
}
function captured(start) {
    let privateBalance = start;
    return () => ++privateBalance;
}
for (let i = 0; i < 2000; ++i) {
    if (calculate(0) !== 20) throw new Error("shadowed lexical");
}
for (const mode of [1, 2, 3]) {
    try {
        calculate(mode);
        throw new Error("missing exception");
    } catch (error) {
        if (!(error instanceof (mode === 3 ? TypeError : ReferenceError))) throw error;
        console.log(error.name);
    }
}
const a = captured(7), b = captured(3);
console.log(calculate(0), a(), b(), a());
