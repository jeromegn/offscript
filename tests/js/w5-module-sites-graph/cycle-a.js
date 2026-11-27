import { readA, earlyReads } from "./cycle-b.js";
export const aValue = { n: 3 };
export function cycleA(i) { return readA() + (i & 1); }
export { earlyReads };
