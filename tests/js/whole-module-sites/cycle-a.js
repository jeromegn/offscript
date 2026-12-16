import { peek, peekConst } from "./cycle-b.js";
export var aState = "a0";
export const seen = [peek()];
aState = "a1";
seen.push(peek());
export const seenConst = peekConst();
export const aConst = "c";
aState = "a2";
