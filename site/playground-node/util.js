// Argument parsing for virtual command lines. Supports short aliases, grouped
// flags, long options with or without =, defaults, repeated values and --.
export function parseArgs(config = {}) {
  const {
    args = process.argv.slice(2), options = {}, strict = true,
    allowPositionals = !strict, allowNegative = false,
  } = config;
  if (config.tokens) throw new Error('parseArgs tokens are unavailable in the playground');
  const values = Object.create(null);
  const aliases = Object.create(null);
  const positionals = [];
  for (const [name, option] of Object.entries(options)) {
    if (option.short) aliases[option.short] = name;
  }
  function fail(code, message) { throw Object.assign(new TypeError(message), {code}); }

  let ended = false;
  for (let i = 0; i < args.length; ++i) {
    const arg = args[i];
    if (!ended && arg === '--') { ended = true; continue; }
    if (ended || arg === '-' || !arg.startsWith('-')) {
      if (!allowPositionals) fail('ERR_PARSE_ARGS_UNEXPECTED_POSITIONAL', 'Unexpected argument ' + arg);
      positionals.push(arg);
      continue;
    }
    const long = arg.startsWith('--');
    let rest = arg.slice(long ? 2 : 1);
    do {
      const equals = long ? rest.indexOf('=') : -1;
      let name = long ? (equals < 0 ? rest : rest.slice(0, equals)) : aliases[rest[0]] || rest[0];
      let item = equals < 0 ? true : rest.slice(equals + 1);
      rest = long ? '' : rest.slice(1);
      if (long && allowNegative && name.startsWith('no-') && !Object.hasOwn(options, name)) {
        name = name.slice(3);
        item = false;
      }
      const option = Object.hasOwn(options, name) ? options[name] : undefined;
      if (!option && strict) fail('ERR_PARSE_ARGS_UNKNOWN_OPTION', 'Unknown option ' + arg);
      if (option?.type === 'string') {
        if (item === true) {
          item = rest || args[++i];
          if (strict && (item === undefined || (!rest && item.length > 1 && item.startsWith('-')))) {
            fail('ERR_PARSE_ARGS_INVALID_OPTION_VALUE', 'Expected value for --' + name);
          }
          rest = '';
        }
      } else if (strict && equals >= 0) {
        fail('ERR_PARSE_ARGS_INVALID_OPTION_VALUE', 'Unexpected value for --' + name);
      }
      if (name === '__proto__') continue;
      if (option?.multiple) (values[name] ??= []).push(item);
      else values[name] = item;
    } while (rest);
  }
  for (const [name, option] of Object.entries(options)) {
    if (name !== '__proto__' && option.default !== undefined && !Object.hasOwn(values, name)) {
      values[name] = option.default;
    }
  }
  return { values, positionals };
}

export const TextEncoder = globalThis.TextEncoder;
export const TextDecoder = globalThis.TextDecoder;
export const promisify = fn => function (...args) {
  return new Promise((resolve, reject) => {
    fn.call(this, ...args, (error, value) => error ? reject(error) : resolve(value));
  });
};

export default { parseArgs, TextEncoder, TextDecoder, promisify };
