// Warm scale before apply to exercise cross-batch inlining of a live target.
const http = require("node:http");

function scale(x) { return x * 2; }
function apply(fn, x) { return fn(x + 1) + x; }
function transform(point, k) {
  return (point.x + point.y) * k + (point.z - point.x) * k;
}

const points = [{ x: 1, y: 2, z: 3 }, { x: 7, y: 8, z: 9 }];
http.createServer((req, res) => {
  let sum = 0;
  if (req.url === "/scale") {
    for (let i = 0; i < 20000; i++) sum += scale(i);
  } else if (req.url === "/call") {
    for (let i = 0; i < 20000; i++) sum += apply(scale, i);
  } else if (req.url === "/point") {
    for (let i = 0; i < 20000; i++) sum += transform(points[i & 1], i);
  } else {
    res.statusCode = 404;
  }
  res.end(String(sum));
}).listen(8000);
