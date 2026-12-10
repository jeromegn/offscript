
#[test]
fn wasm_json_quote_and_runtime_parse_handle_errors_and_utf16() {
    // JSON.stringify and JSON.parse no longer route through the __es
    // json_quote/json_string hooks: parsing moved into the runtime in
    // 4001d4bca and stringification in f44238677. Check the remaining Wasm
    // quote helper directly against the runtime's JSON.stringify, and the
    // runtime's parser against round trips and malformed input.
    let artifact = offscript::http::compile_http(r#"
        var nativeQuote = __es.json_quote;
        function equal(a, b, label) { if (a !== b) throw new Error(label + ': ' + a + ' != ' + b); }
        function decoded(value) {
            try { return 'ok:' + JSON.stringify(JSON.parse(value)); }
            catch (error) { return 'error:' + error.name; }
        }
        var values = ['', 'plain text', 'quote " and slash \\', '\b\f\n\r\t',
            'Café 😀', '  ', '\ud800', '\udfff', '\ud800x', 'x\udfff',
            '𐀀', '􏿿', '\ud800𐀀\udfff'];
        for (var i = 0; i < 128; i++) values.push(String.fromCharCode(i));
        var mixed = '';
        for (i = 0; i < 256; i++) mixed += String.fromCharCode((i * 4051) % 65536);
        values.push(mixed);
        for (i = 0; i < values.length; i++) {
            var text = JSON.stringify(values[i]);
            equal(nativeQuote(values[i]), text, 'quote ' + i);
            equal(JSON.parse(text), values[i], 'round trip ' + i);
            var nested = [values[i], {key: values[i], items: [null, true, 23]}];
            var copy = JSON.parse(JSON.stringify(nested));
            equal(copy[0], values[i], 'nested ' + i);
            equal(copy[1].key, values[i], 'nested key ' + i);
            equal(JSON.stringify(copy[1].items), '[null,true,23]', 'nested items ' + i);
        }
        var valid = {
            '"\\u0041\\u00e9\\uD83D\\uDE00"': 'ok:"Aé😀"',
            '"\\/\\\\\\\""': 'ok:"/\\\\\\""',
            '{"__proto__":{"x":1},"a":2,"a":3}': 'ok:{"__proto__":{"x":1},"a":3}',
            '["", "abc", "é"]': 'ok:["","abc","é"]',
        };
        for (var input in valid) equal(decoded(input), valid[input], input);
        var invalid = ['"unterminated', '"bad\\q"', '"bad\n"', '"\\uX000"', '"\\u000X"',
            '{bare:1}', '{"a":}', '["a",]', '"valid" trailing'];
        var escaped = '"a\\u0041\\n\\\\\\\"z"';
        for (i = 0; i < escaped.length; i++) invalid.push(escaped.slice(0, i));
        for (i = 0; i < invalid.length; i++) equal(decoded(invalid[i]), 'error:SyntaxError', invalid[i]);
        equal(decoded(escaped), 'ok:"aA\\n\\\\\\"z"', escaped);
        print('JSON strings ok');
    "#).unwrap();
    assert_eq!(
        offscript::execute_javascript(&artifact.wasm).unwrap(),
        "JSON strings ok\n"
    );
}
