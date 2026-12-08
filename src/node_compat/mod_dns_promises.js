// node:dns/promises — Promise-based DNS lookup over Offscript's opt-in Host hook.
import { promises } from 'node:dns';

export const {
  lookup,
  resolve,
  resolve4,
  resolve6,
  Resolver,
  getServers,
  setServers,
  getDefaultResultOrder,
  setDefaultResultOrder,
  ADDRCONFIG,
  V4MAPPED,
  ALL,
  NODATA, FORMERR, SERVFAIL, NOTFOUND, NOTIMP, REFUSED, BADQUERY, BADNAME,
  BADFAMILY, BADRESP, CONNREFUSED, TIMEOUT, EOF, FILE, NOMEM, DESTRUCTION,
  BADSTR, BADFLAGS, NONAME, BADHINTS, NOTINITIALIZED, LOADIPHLPAPI,
  ADDRGETNETWORKPARAMS, CANCELLED,
} = promises;

export default promises;
