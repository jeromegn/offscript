// node:stream/promises — promise-returning pipeline() and finished().
//
// pipeline(...streams[, { signal, end }]) resolves with the value returned by
// a final async-function destination (otherwise undefined) and rejects on the
// first stream error or abort. finished(stream[, options]) resolves when the
// stream is done and rejects with its error.
import { promises } from 'node:stream';

export const pipeline = promises.pipeline;
export const finished = promises.finished;
export default promises;
