// Use the same node:http handlers on Offscript and Node. Prepare the orders
// and individual CSV rows once, then process the full array on every request.
import { createServer } from "node:http";

const orders = Array.from({ length: 1024 }, (_, i) => ({
  id: i, price: 340 + i * 11, qty: 1 + i % 10, discount: i % 4,
  active: i % 7 !== 0, shipped: i % 3 !== 0, returned: i % 11 === 0, archived: i % 13 === 0,
}));
const lines = orders.map(o => [
  o.id, o.price, o.qty, o.discount, o.active, o.shipped, o.returned, o.archived,
].join(",") + "\n");
const title = "id,price,qty,discount,active,shipped,returned,archived\n";

function csv(rows) {
  let text = title;
  for (let i = 0; i < rows.length; ++i) {
    const row = rows[i];
    if (typeof row === "string") text += row;
  }
  return text;
}

function active(o) {
  if (o.archived || !o.active) return false;
  if (o.returned) return false;
  return o.shipped && o.qty > 0;
}

function count(list) {
  let total = 0;
  for (let i = 0; i < list.length; ++i) if (active(list[i])) ++total;
  return total;
}

function gross(o) { return o.price * o.qty; }
function net(o) { return gross(o) - o.discount; }
function invoice(o) { return net(o) * 1.13; }

function sum(list) {
  let total = 0;
  for (let i = 0; i < list.length; ++i) total += invoice(list[i]);
  return total;
}

const server = createServer((req, res) => {
  switch (req.url) {
    case "/csv": return res.end(csv(lines));
    case "/fields": return res.end(String(count(orders)));
    case "/chain": return res.end(String(sum(orders)));
    default: return res.end("ok");
  }
});
server.listen(0, "127.0.0.1", () => console.log("Ready on port", server.address().port));
