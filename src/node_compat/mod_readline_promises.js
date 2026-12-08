// node:readline/promises — Promise-based readline interface.
// Zero RegExp literals (runtime source rule).
import { promises } from 'node:readline';

export const { Interface, Readline, createInterface } = promises;
export default promises;
