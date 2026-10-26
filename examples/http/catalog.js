// Behavioral port of Perry's examples/wasi_http_component/app.ts.
// Both Ferroscript and QuickJS run this exact file. See catalog.md for the
// supported URL/case-folding subset and benchmark methodology.

function catalogLower(text) {
  // ASCII and Latin-1 capitals, sufficient for the catalog's product names.
  var result = '';
  for (var i = 0; i < text.length; i++) {
    var code = text.charCodeAt(i);
    if ((code >= 65 && code <= 90) || (code >= 192 && code <= 222 && code !== 215)) code += 32;
    result += String.fromCharCode(code);
  }
  return result;
}

function catalogHex(code) {
  if (code >= 48 && code <= 57) return code - 48;
  if (code >= 65 && code <= 70) return code - 55;
  if (code >= 97 && code <= 102) return code - 87;
  throw new Error('URI malformed');
}

function catalogDecode(text) {
  // Strict UTF-8 percent decoding, including overlong/surrogate rejection.
  var result = '';
  for (var i = 0; i < text.length; i++) {
    var character = text[i];
    if (character === '+') { result += ' '; continue; }
    if (character !== '%') { result += character; continue; }
    if (i + 2 >= text.length) throw new Error('URI malformed');
    var code = catalogHex(text.charCodeAt(i + 1)) * 16 + catalogHex(text.charCodeAt(i + 2));
    i += 2;
    var remaining = 0;
    var minimum = 0;
    if (code >= 194 && code <= 223) { code -= 192; remaining = 1; minimum = 128; }
    else if (code >= 224 && code <= 239) { code -= 224; remaining = 2; minimum = 2048; }
    else if (code >= 240 && code <= 244) { code -= 240; remaining = 3; minimum = 65536; }
    else if (code >= 128) throw new Error('URI malformed');
    for (var j = 0; j < remaining; j++) {
      if (i + 3 >= text.length || text[i + 1] !== '%') throw new Error('URI malformed');
      var byte = catalogHex(text.charCodeAt(i + 2)) * 16 + catalogHex(text.charCodeAt(i + 3));
      if (byte < 128 || byte > 191) throw new Error('URI malformed');
      code = code * 64 + byte - 128;
      i += 3;
    }
    if (code < minimum || code > 1114111 || (code >= 55296 && code <= 57343)) throw new Error('URI malformed');
    if (code <= 65535) result += String.fromCharCode(code);
    else {
      code -= 65536;
      result += String.fromCharCode(55296 + Math.floor(code / 1024), 56320 + code % 1024);
    }
  }
  return result;
}

function catalogQuery(search) {
  // Pairs preserve first-value-wins semantics, including prototype-like keys.
  var params = [];
  var fields = search.split('&');
  for (var i = 0; i < fields.length; i++) {
    var field = fields[i];
    if (field === '') continue;
    var separator = field.indexOf('=');
    var name = catalogDecode(separator < 0 ? field : field.slice(0, separator));
    var value = catalogDecode(separator < 0 ? '' : field.slice(separator + 1));
    if (catalogParam(params, name) === undefined) params.push([name, value]);
  }
  return params;
}

function catalogParam(params, name) {
  for (var i = 0; i < params.length; i++) if (params[i][0] === name) return params[i][1];
  return undefined;
}

function catalogProductPath(path) {
  if (path.slice(0, 14) !== '/api/products/' || path.length === 14) return false;
  for (var i = 14; i < path.length; i++) {
    var code = path.charCodeAt(i);
    if (code < 48 || code > 57) return false;
  }
  return true;
}

class Catalog {
  constructor() {
    this.products = JSON.parse('[{"id":1,"name":"Apples","category":"fruit","priceCents":250,"stock":40,"tags":["local","fresh"]},{"id":2,"name":"Bananas","category":"fruit","priceCents":180,"stock":25,"tags":["fresh"]},{"id":3,"name":"Café beans","category":"drinks","priceCents":1250,"stock":12,"tags":["organic","roasted"]},{"id":4,"name":"Green tea","category":"drinks","priceCents":650,"stock":18,"tags":["organic"]},{"id":5,"name":"Sourdough","category":"bakery","priceCents":550,"stock":8,"tags":["local","fresh"]},{"id":6,"name":"Croissant","category":"bakery","priceCents":320,"stock":0,"tags":["fresh"]}]');
  }

  search(category, query, inStock) {
    return this.products
      .filter(product => category === '' || product.category === category)
      .filter(product => catalogLower(product.name).indexOf(catalogLower(query)) >= 0)
      .filter(product => !inStock || product.stock > 0)
      .sort((a, b) => a.priceCents - b.priceCents);
  }

  find(id) { return this.products.find(product => product.id === id); }

  summary() {
    var names = this.products.map(product => product.category);
    var categories = [];
    for (var i = 0; i < names.length; i++) {
      if (categories.indexOf(names[i]) < 0) categories.push(names[i]);
    }
    return {
      products: this.products.length,
      categories: categories.length,
      unitsInStock: this.products.reduce((sum, product) => sum + product.stock, 0),
      inventoryValueCents: this.products.reduce((sum, product) => sum + product.priceCents * product.stock, 0)
    };
  }
}

function catalogJson(value, status) {
  var headers = { 'content-type': 'application/json; charset=utf-8' };
  if (status === 405) headers.allow = 'GET';
  return new Response(JSON.stringify(value) + '\n', { status: status === undefined ? 200 : status, headers: headers });
}

var catalog = new Catalog();
serve(function (request) {
  try {
    if (request.method !== 'GET') return catalogJson({ error: 'This demo supports GET only' }, 405);
    // The HTTP host supplies an absolute URL. This is not a general URL parser.
    var target = request.url.slice(request.url.indexOf('/', request.url.indexOf('://') + 3));
    var fragment = target.indexOf('#');
    if (fragment >= 0) target = target.slice(0, fragment);
    var question = target.indexOf('?');
    var path = question < 0 ? target : target.slice(0, question);
    var params = catalogQuery(question < 0 ? '' : target.slice(question + 1));
    if (path === '/' || path === '/health') return catalogJson({ ok: true, service: 'Perry WASI HTTP catalog' });
    if (path === '/api/products') {
      var products = catalog.search(catalogParam(params, 'category') || '', catalogParam(params, 'q') || '', catalogParam(params, 'inStock') === 'true');
      return catalogJson({ count: products.length, products: products });
    }
    if (catalogProductPath(path)) {
      var id = Number(path.slice(14));
      var product = catalog.find(id);
      return product === undefined ? catalogJson({ error: 'Product not found', id: id }, 404) : catalogJson(product);
    }
    if (path === '/api/stats') return catalogJson({ inventory: catalog.summary() });
    return catalogJson({ error: 'Route not found', path: path }, 404);
  } catch (error) {
    return catalogJson({ error: error instanceof Error ? error.message : String(error) }, 400);
  }
});
