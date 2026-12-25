import { late } from "./main.js";
export let count = 0;
export function bump() { count++; }
export const views = { get count() { return count; }, get late() { return late; } };
export let dead = 0;
for (let i = 0; i < 100; i++) {
  try { views.late; } catch (error) { if (error instanceof ReferenceError) dead++; }
}
