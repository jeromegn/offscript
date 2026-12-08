// node:timers
const core = __es.node_core;
const T = core.timers;
export default T;
export const {
  setTimeout, clearTimeout, setInterval, clearInterval, setImmediate, clearImmediate, active, unenroll, enroll,
} = T;
export const promises = core.getTimersPromises();
