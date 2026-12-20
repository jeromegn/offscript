const rules = new Map();
const filters = [/^order\./, /^invoice\./, /^user\./];
for (let i = 0; i < 64; ++i) {
  rules.set('tenant-' + i, { filter: filters[i % 3], destination: 'queue-' + i });
}
function handle(body) {
  const event = JSON.parse(body);
  const rule = rules.get(event.tenant);
  return JSON.stringify({
    id: event.id,
    destination: rule && rule.filter.test(event.type) ? rule.destination : 'skip',
  });
}
globalThis.handle = handle;
for (let i = 0; i < 25; ++i) {
  const body = JSON.stringify({ id: i, tenant: 'tenant-' + i, type: 'order.created' });
  const result = JSON.parse(handle(body));
  if (result.id !== i || result.destination !== (i % 3 === 0 ? 'queue-' + i : 'skip')) {
    throw new Error('Incorrect webhook response');
  }
}
console.log('ready');
