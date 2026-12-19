import { Hono } from 'hono';
import { z } from 'zod';
import { h } from 'preact';
import { renderToString } from 'preact-render-to-string';

const PRODUCTS = Array.from({ length: 24 }, (_, i) => ({
  id: i + 1,
  sku: 'SKU-' + String(1000 + i),
  title: 'Cloud Instance Plan #' + (i + 1),
  category: i % 2 === 0 ? 'compute' : 'storage',
  priceCents: 1200 + i * 450,
  stock: (i * 7) % 19,
  featured: i % 4 === 0,
  tags: i % 2 === 0 ? ['nvme', 'dedicated'] : ['replicated', 's3'],
}));

const OrderPayload = z.object({
  name: z.string().min(1).max(2048),
  count: z.number().int().min(0).max(100000),
});

function ProductCard({ item }) {
  return h('article', { className: item.featured ? 'card featured' : 'card', 'data-sku': item.sku },
    h('header', null,
      h('h3', null, item.title),
      h('span', { className: 'sku' }, item.sku),
    ),
    h('p', { className: 'price' }, '$' + (item.priceCents / 100).toFixed(2) + '/mo'),
    h('ul', { className: 'tags' },
      item.tags.map((t) => h('li', { key: t }, t))
    ),
    h('footer', null,
      item.stock > 0
        ? h('span', { className: 'ok' }, item.stock + ' available')
        : h('span', { className: 'out' }, 'Backordered')
    )
  );
}

function CatalogPage({ category, items, inStockCount }) {
  return h('div', { className: 'layout' },
    h('header', { className: 'top' },
      h('strong', null, 'Offscript Storefront'),
      h('span', { className: 'summary' }, items.length + ' plans · ' + inStockCount + ' in stock · filter: ' + category),
    ),
    h('main', { className: 'grid' },
      items.map((item) => h(ProductCard, { key: item.id, item }))
    )
  );
}

const app = new Hono();
app.onError((err, c) => c.text('HONO_ERR: ' + (err && (err.stack || err.message || err)), 500));

app.use('*', async (c, next) => {
  await next();
  c.header('x-app', 'hono-preact-zod');
});

app.get('/fixed', (c) => c.text('Hello, world!'));

app.get('/ssr', (c) => {
  const category = c.req.query('category') || 'all';
  const items = category === 'all' ? PRODUCTS : PRODUCTS.filter((p) => p.category === category);
  let inStockCount = 0;
  for (let i = 0; i < items.length; i++) {
    if (items[i].stock > 0) inStockCount++;
  }
  const html = '<!doctype html>' + renderToString(h(CatalogPage, { category, items, inStockCount }));
  return c.html(html);
});

app.post('/json', async (c) => {
  const body = await c.req.json();
  const parsed = OrderPayload.parse(body);
  const selected = PRODUCTS.slice(0, 6).map((p) => ({
    sku: p.sku,
    qty: (parsed.count % 3) + 1,
    lineCents: p.priceCents * ((parsed.count % 3) + 1),
  }));
  let subtotalCents = 0;
  for (let i = 0; i < selected.length; i++) subtotalCents += selected[i].lineCents;
  return c.json({ ok: true, customer: parsed.name.slice(0, 16), total: parsed.count + 1, lineItems: selected.length, subtotalCents });
});

export default app;
