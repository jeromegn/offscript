import { aValue } from "./cycle-a.js";
export function readA() { return aValue.n; }
// cycle-a imports this module first, so this body runs before cycle-a's:
// its bindings are still uninitialized, many times over.
let early = 0;
for (let i = 0; i < 500; i++) {
  try { readA(); } catch (error) { if (error instanceof ReferenceError) early++; }
}
export function earlyReads() { return early; }
