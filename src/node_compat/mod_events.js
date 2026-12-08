// node:events
const E = __es.node_core.events;
export default E;
export const {
  EventEmitter, EventEmitterAsyncResource, once, on, getEventListeners, getMaxListeners, setMaxListeners,
  addAbortListener, errorMonitor, captureRejectionSymbol, captureRejections, defaultMaxListeners,
  listenerCount, usingDomains, init,
} = E;
