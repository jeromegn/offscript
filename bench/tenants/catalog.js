import app from '../ssr/app.mjs';

globalThis.handle = app.fetch;
async function warm() {
  const body = JSON.stringify({ name: 'x'.repeat(1002), count: 41 });
  for (let i = 0; i < 10; ++i) {
    const request = i % 2
      ? new Request('http://localhost/json', { method: 'POST', body })
      : new Request('http://localhost/ssr?category=compute');
    const response = await app.fetch(request);
    const text = await response.text();
    if (response.status !== 200 || response.headers.get('x-app') !== 'hono-preact-zod'
        || (i % 2 ? text !== '{"ok":true,"customer":"xxxxxxxxxxxxxxxx","total":42,"lineItems":6,"subtotalCents":41850}'
                  : text.length !== 3487 || !text.includes('12 plans'))) {
      throw new Error('Incorrect catalog response');
    }
  }
  console.log('ready');
}
warm();
