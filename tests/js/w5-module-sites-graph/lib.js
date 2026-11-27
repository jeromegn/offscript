export let counter = 0;
export function bump(by) { counter += by; return counter; }
export let label = "first";
export function setLabel(next) { label = next; }
export class Shape { constructor(side) { this.side = side; } }
export function area(shape) { return shape.side * shape.side; }
export function double(v) { return v * 2; }
export const frozen = { n: 1 };
