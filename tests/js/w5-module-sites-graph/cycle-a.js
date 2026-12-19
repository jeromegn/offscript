import { readA, earlyReads } from "./cycle-b.js";
export const aValue = { n: 3 };
export function cycleA(i) { return readA() + (i & 1); }
export { earlyReads };

// Both are hoisted before cycle-b runs. Only pending settles here.
var pending, changing;
export { pending, changing };
pending = { count: 1 }, changing = 0;
export function advance() { ++changing; }
