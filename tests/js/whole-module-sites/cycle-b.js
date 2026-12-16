import { aState, aConst } from "./cycle-a.js";
export function peek() { return aState; }
export function peekConst() {
  try { return aConst; } catch (error) { return error.constructor.name; }
}
