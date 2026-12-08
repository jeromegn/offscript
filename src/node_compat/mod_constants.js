// node:constants — combined POSIX/OS/FS/crypto constants.
import { constants as osConstants } from 'node:os';
import { constants as fsConstants } from 'node:fs';
import { constants as cryptoConstants } from 'node:crypto';

const allConstants = Object.freeze(Object.assign(
  {},
  osConstants.errno,
  osConstants.signals,
  fsConstants,
  cryptoConstants,
));

export default allConstants;
