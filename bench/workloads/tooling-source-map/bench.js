// source-map 0.6.1 on a real map (jQuery 3.7.1's jquery.min.map, held in
// __rawMap as an object literal). Per iteration: build a consumer (the VLQ
// decode of `mappings` happens lazily on first use), walk every mapping,
// rebuild a map from the consumer with a generator, serialize it, and look up
// positions in both directions.
var __bench = (function () {
  function mix(h, s) {
    for (var i = 0; i < s.length; i++) { h ^= s.charCodeAt(i); h = Math.imul(h, 0x01000193); }
    return h;
  }
  return {
    run: function () {
      var consumer = new sourceMap.SourceMapConsumer(__rawMap);
      var mappings = [];
      consumer.eachMapping(function (m) { mappings.push(m); });
      var generator = sourceMap.SourceMapGenerator.fromSourceMap(consumer);
      var text = generator.toString();
      // Lookups: every 3rd mapping's generated position, and the original one back.
      var h = 0x811c9dc5, lookups = 0;
      for (var i = 0; i < mappings.length; i += 3) {
        var m = mappings[i];
        var o = consumer.originalPositionFor({ line: m.generatedLine, column: m.generatedColumn });
        h = mix(h, String(o.line) + ':' + String(o.column) + ':' + String(o.name));
        if (m.originalLine != null) {
          var g = consumer.generatedPositionFor({ source: m.source, line: m.originalLine, column: m.originalColumn });
          h = mix(h, String(g.line) + ':' + String(g.column));
        }
        lookups++;
      }
      return { mappings: mappings.length, text: text, lookups: lookups, lookupHash: h >>> 0 };
    },
    check: function (r) {
      var th = mix(0x811c9dc5, r.text) >>> 0;
      return 'mappings=' + r.mappings + ' out=' + r.text.length + ' map=' + th.toString(16) +
        ' lookups=' + r.lookups + ' lookupHash=' + r.lookupHash.toString(16);
    }
  };
})();
