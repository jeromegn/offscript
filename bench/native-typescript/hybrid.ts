function multiplyAdd(value: number, scale: number, offset: number): number {
    const scaled = value * scale;
    return scaled + offset;
}

const result = multiplyAdd(6, 7, 1);
const summary = { label: "result: ", value: result };
console.log(summary.label + summary.value);
