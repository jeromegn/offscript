// app-text: text processing as done by page scripts (search, highlight,
// linkify, import, preview rendering). Input is a ~200 KB generated document
// with prose, emails, URLs, ISO dates, hashtags, markdown-ish markup and an
// embedded CSV block.
var __bench = (function () {
  function makeRng(seed) {
    var s = seed >>> 0;
    return function () { s = (Math.imul(s, 1664525) + 1013904223) >>> 0; return s / 4294967296; };
  }
  function mix(h, x) { return Math.imul(h ^ (x | 0), 16777619) >>> 0; }
  function hashString(h, str) {
    for (var i = 0; i < str.length; i++) h = mix(h, str.charCodeAt(i));
    return h;
  }

  var WORDS = ('the of and to in is that for it as was with be by on not he this are or his from at which but have an had they you were their one all we can her has there been if more when will would who so no').split(' ')
    .concat('system network request response render component state browser script module function object string number array promise event handler stream buffer parser layout style'.split(' '));
  var DOMAINS = ['example.com', 'mail.test', 'corp.example.org', 'dev.local'];
  var doc, csv, code, markdown;

  function sentence(rng) {
    var n = 6 + Math.floor(rng() * 12), parts = [];
    for (var i = 0; i < n; i++) {
      var w = WORDS[Math.floor(rng() * WORDS.length)], r = rng();
      if (i === 0) w = w.charAt(0).toUpperCase() + w.slice(1);
      else if (r < 0.03) w = 'user' + Math.floor(rng() * 900) + '@' + DOMAINS[Math.floor(rng() * DOMAINS.length)];
      else if (r < 0.05) w = 'https://' + DOMAINS[Math.floor(rng() * DOMAINS.length)] + '/' + WORDS[Math.floor(rng() * WORDS.length)] + '?id=' + Math.floor(rng() * 1000);
      else if (r < 0.07) w = '20' + String(10 + Math.floor(rng() * 15)) + '-' + String(1 + Math.floor(rng() * 12)).padStart(2, '0') + '-' + String(1 + Math.floor(rng() * 28)).padStart(2, '0');
      else if (r < 0.09) w = '#' + w;
      else if (r < 0.11) w = '$' + Math.floor(rng() * 5000) + '.' + String(Math.floor(rng() * 100)).padStart(2, '0');
      parts.push(w);
    }
    return parts.join(' ') + (rng() < 0.15 ? '?' : '.');
  }

  function makeCsv(rng, rows) {
    var out = ['id,name,city,amount,note'];
    for (var i = 0; i < rows; i++) {
      var note = rng() < 0.2 ? '"said ""hi"", then left"' : rng() < 0.1 ? '"multi\nline"' : WORDS[Math.floor(rng() * WORDS.length)];
      out.push(i + ',' + (rng() < 0.3 ? '"Doe, Jane ' + i + '"' : 'name' + i) + ',' + WORDS[Math.floor(rng() * 30)] + ',' + (Math.floor(rng() * 100000) / 100) + ',' + note);
    }
    return out.join('\n') + '\n';
  }

  function parseCsv(text) {
    var rows = [], row = [], field = '', i = 0, n = text.length, inQuotes = false;
    while (i < n) {
      var c = text.charCodeAt(i);
      if (inQuotes) {
        if (c === 34) { if (text.charCodeAt(i + 1) === 34) { field += '"'; i++; } else inQuotes = false; }
        else field += text.charAt(i);
      } else if (c === 34) inQuotes = true;
      else if (c === 44) { row.push(field); field = ''; }
      else if (c === 10) { row.push(field); rows.push(row); row = []; field = ''; }
      else if (c !== 13) field += text.charAt(i);
      i++;
    }
    if (field !== '' || row.length) { row.push(field); rows.push(row); }
    return rows;
  }
  function toCsv(rows) {
    return rows.map(function (r) {
      return r.map(function (f) { return /[",\n]/.test(f) ? '"' + f.replace(/"/g, '""') + '"' : f; }).join(',');
    }).join('\n') + '\n';
  }

  function inline(s) {
    return s.replace(/&/g, '&amp;').replace(/</g, '&lt;')
      .replace(/`([^`]+)`/g, '<code>$1</code>')
      .replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
      .replace(/\*(.+?)\*/g, '<em>$1</em>')
      .replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, '<a href="$2">$1</a>');
  }
  function markdownToHtml(src) {
    var lines = src.split('\n'), out = [], list = null, para = [];
    function flush() { if (para.length) { out.push('<p>' + inline(para.join(' ')) + '</p>'); para = []; } if (list) { out.push('</' + list + '>'); list = null; } }
    for (var i = 0; i < lines.length; i++) {
      var line = lines[i], m;
      if ((m = /^(#{1,6})\s+(.*)$/.exec(line))) { flush(); out.push('<h' + m[1].length + '>' + inline(m[2]) + '</h' + m[1].length + '>'); }
      else if ((m = /^\s*([-*]|\d+\.)\s+(.*)$/.exec(line))) {
        var kind = m[1].length > 1 || m[1] === '-' && false ? 'ol' : 'ul';
        if (list !== kind) { if (list) out.push('</' + list + '>'); out.push('<' + kind + '>'); list = kind; }
        out.push('<li>' + inline(m[2]) + '</li>');
      } else if (line.trim() === '') flush();
      else { if (list) flush(); para.push(line.trim()); }
    }
    flush();
    return out.join('\n');
  }

  // hand-written lexer vs sticky-regex lexer over the same code
  function lexManual(src) {
    var i = 0, n = src.length, counts = { id: 0, num: 0, str: 0, op: 0, ws: 0 };
    while (i < n) {
      var c = src.charCodeAt(i);
      if (c === 32 || c === 10 || c === 9) { while (i < n && (src.charCodeAt(i) === 32 || src.charCodeAt(i) === 10)) i++; counts.ws++; }
      else if ((c >= 97 && c <= 122) || (c >= 65 && c <= 90) || c === 95 || c === 36) { while (i < n) { c = src.charCodeAt(i); if ((c >= 97 && c <= 122) || (c >= 65 && c <= 90) || c === 95 || c === 36 || (c >= 48 && c <= 57)) i++; else break; } counts.id++; }
      else if (c >= 48 && c <= 57) { while (i < n && ((c = src.charCodeAt(i)) >= 48 && c <= 57 || c === 46)) i++; counts.num++; }
      else if (c === 34 || c === 39) { var q = c; i++; while (i < n && src.charCodeAt(i) !== q) { if (src.charCodeAt(i) === 92) i++; i++; } i++; counts.str++; }
      else { i++; counts.op++; }
    }
    return counts;
  }
  function lexSticky(src) {
    var re = /\s+|([A-Za-z_$][\w$]*)|(\d+(?:\.\d+)?)|("(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*')|([\s\S])/y, counts = { id: 0, num: 0, str: 0, op: 0, ws: 0 }, m;
    re.lastIndex = 0;
    while (re.lastIndex < src.length && (m = re.exec(src)) !== null) {
      if (m[1]) counts.id++; else if (m[2]) counts.num++; else if (m[3]) counts.str++; else if (m[4]) counts.op++; else counts.ws++;
    }
    return counts;
  }

  return {
    setup: function () {
      var rng = makeRng(31337), paras = [], i, md = [];
      for (i = 0; i < 520; i++) {
        var s = [], n = 3 + Math.floor(rng() * 5);
        for (var k = 0; k < n; k++) s.push(sentence(rng));
        paras.push(s.join(' '));
      }
      doc = paras.join('\n\n');
      for (i = 0; i < 60; i++) {
        md.push('## Section ' + i + ': ' + sentence(rng));
        md.push(sentence(rng) + ' **' + WORDS[i % 40] + '** and *' + WORDS[(i * 7) % 40] + '* with `code' + i + '` see [docs](https://example.com/d/' + i + ').');
        md.push('');
        for (var l = 0; l < 4; l++) md.push((i % 2 ? (l + 1) + '. ' : '- ') + sentence(rng));
        md.push('');
      }
      markdown = md.join('\n');
      csv = makeCsv(rng, 700);
      var c = [];
      for (i = 0; i < 300; i++) c.push('var ' + WORDS[i % 50] + i + ' = compute(' + i + ', "' + WORDS[(i * 3) % 50] + '", ' + (i % 9) + '.5) + \'x\\\'y\' * values[' + (i % 17) + '];');
      code = c.join('\n');
    },
    run: function () {
      var out = {}, i, m, re;
      // 1. split / join / indexOf / slice / charCodeAt loops
      var lines = doc.split('\n'), words = doc.split(/\s+/);
      var joined = words.join(' ');
      var hits = 0, at = -1;
      while ((at = doc.indexOf('the ', at + 1)) !== -1) hits++;
      var upper = 0, vowels = 0, digits = 0;
      for (i = 0; i < 60000; i++) {
        var c = doc.charCodeAt(i);
        if (c >= 65 && c <= 90) upper++;
        else if (c === 101 || c === 97 || c === 105 || c === 111 || c === 117) vowels++;
        else if (c >= 48 && c <= 57) digits++;
      }
      var starts = 0, ends = 0, incl = 0, longest = '';
      for (i = 0; i < lines.length; i++) {
        var ln = lines[i].trim();
        if (ln.startsWith('The')) starts++;
        if (ln.endsWith('?')) ends++;
        if (ln.includes('browser')) incl++;
        if (ln.length > longest.length) longest = ln;
      }
      out.basic = [lines.length, words.length, joined.length, hits, upper, vowels, digits, starts, ends, incl, longest.length, longest.slice(0, 20).toUpperCase()].join(',');

      // 2. word frequency
      var freq = {}, lower = doc.toLowerCase(), total = 0;
      re = /[a-z']+/g;
      while ((m = re.exec(lower)) !== null) { freq[m[0]] = (freq[m[0]] || 0) + 1; total++; }
      var top = Object.keys(freq).sort(function (a, b) { return freq[b] - freq[a] || (a < b ? -1 : 1); }).slice(0, 8);
      out.freq = [total, Object.keys(freq).length, top.map(function (w) { return w + '=' + freq[w]; }).join(',')].join(',');

      // 3. regexps: captures, named groups, lookahead, replace callbacks
      var emails = {}, emailCount = 0;
      doc.replace(/(\w+)@([\w.]+\.\w+)/g, function (all, user, domain) { emails[domain] = (emails[domain] || 0) + 1; emailCount++; return all; });
      var years = {}, months = 0;
      var dre = /(?<y>\d{4})-(?<m>\d\d)-(?<d>\d\d)/g;
      while ((m = dre.exec(doc)) !== null) { years[m.groups.y] = (years[m.groups.y] || 0) + 1; months += +m.groups.m; }
      var urls = doc.match(/https?:\/\/[^\s?]+\?id=\d+/g) || [];
      var tags = Array.from(doc.matchAll(/#(\w+)(?=[\s.?])/g), function (x) { return x[1]; });
      var prices = 0, sumCents = 0;
      doc.replace(/\$(\d+)\.(\d\d)\b/g, function (all, d, c) { prices++; sumCents += +d * 100 + +c; return all; });
      var redacted = doc.replace(/[\w.]+@[\w.]+/g, '[email]').replace(/\b(\d{4})-(\d\d)-(\d\d)\b/g, '$3/$2/$1').replace(/\s{2,}/g, ' ');
      var spaced = doc.slice(0, 20000).replace(/\b(\w)(\w*)\b/g, function (_, a, b) { return a.toUpperCase() + b; });
      out.regex = [emailCount, Object.keys(emails).sort().join('|'), JSON.stringify(years), months, urls.length, tags.length, prices, sumCents, redacted.length, hashString(2166136261, redacted.slice(0, 30000)).toString(16), spaced.length, hashString(7, spaced).toString(16)].join(',');

      // 4. lexers: manual charCodeAt vs sticky regexp
      var lm = lexManual(code), ls = lexSticky(code);
      out.lex = [lm.id, lm.num, lm.str, lm.op, ls.id, ls.num, ls.str, ls.op].join(',');

      // 5. CSV round trip
      var rows = parseCsv(csv), back = toCsv(rows), sum = 0, quoted = 0;
      for (i = 1; i < rows.length; i++) { sum += parseFloat(rows[i][3]); if (rows[i][1].indexOf(',') >= 0 || rows[i][4].indexOf('\n') >= 0) quoted++; }
      var records = rows.slice(1).map(function (r) { return { id: parseInt(r[0], 10), name: r[1], city: r[2], amount: Number(r[3]), note: r[4] }; });
      out.csv = [rows.length, rows[0].length, sum.toFixed(2), quoted, back === csv, back.length, records[3].name, records.filter(function (r) { return r.amount > 500; }).length].join(',');

      // 6. markdown-ish to HTML
      var htmlOut = markdownToHtml(markdown);
      out.md = [htmlOut.length, (htmlOut.match(/<h2>/g) || []).length, (htmlOut.match(/<li>/g) || []).length, (htmlOut.match(/<a href/g) || []).length, hashString(2166136261, htmlOut).toString(16)].join(',');
      return out;
    },
    check: function (o) { return [o.basic, o.freq, o.regex, o.lex, o.csv, o.md].join('|'); }
  };
})();
