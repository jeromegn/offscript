function multiplyAdd(value: number, scale: number, offset: number): number {
    return value * scale + offset;
}

const record = { value: multiplyAdd(6, 7, 1) };
const alias = record;
const next = multiplyAdd(alias.value, 2, 0);
console.log("roundtrip: " + next);
