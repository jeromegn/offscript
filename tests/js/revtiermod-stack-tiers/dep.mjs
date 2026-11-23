import { late } from "../revtiermod-stack-tiers.mjs";
export function readLate() { return [late, 1, 2].join(","); }
export function writeImport() { function inner() { late = 4; } inner(); }
