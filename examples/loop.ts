function multiplyAdd(value: number, scale: number, offset: number): number {
    return value * scale + offset;
}

// The same record uses a boxed field, a native f64 field, or a scalar local,
// depending on which compiler path is selected.
function workload(iterations: number): number {
    let total = 0;
    for (let i = 0; i < iterations; i++) {
        const record = { value: multiplyAdd(i, 2, 1) };
        total += multiplyAdd(record.value, 1, 0);
    }
    return total;
}

// Same computation without the object boundary, to isolate arithmetic overhead.
function numeric(iterations: number): number {
    let total = 0;
    for (let i = 0; i < iterations; i++) {
        total += multiplyAdd(multiplyAdd(i, 2, 1), 1, 0);
    }
    return total;
}

// Benchmark exports are called separately after this startup check.
console.log("loop: " + workload(10));
