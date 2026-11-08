// Small control for linked TypeScript hint propagation, separate from PLB.
function advance(value: number, step: number): number {
    return value + step;
}

function accumulate(start: number, count: number): number {
    let result = start;
    for (let i = 0; i < count; i += 1) {
        result = advance(result, 0.5);
    }
    return result;
}
console.log(accumulate(2, 10000000));
