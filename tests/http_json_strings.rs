#![cfg(feature = "http")]

#[test]
fn wasm_json_string_helpers_match_fallback_including_errors_and_utf16() {
    let artifact = ferroscript::http::compile_http(r#"
        var nativeQuote = __es.json_quote, nativeString = __es.json_string;
        var quoteCalls = 0, stringCalls = 0;
        function countedQuote(text) { quoteCalls++; return nativeQuote(text); }
        function countedString(text, at) { stringCalls++; return nativeString(text, at); }
        function mode(fast) {
            __es.json_quote = fast ? countedQuote : undefined;
            __es.json_string = fast ? countedString : undefined;
        }
        function equal(a, b) { if (a !== b) throw new Error(a + ' != ' + b); }
        function encoded(value, fast) { mode(fast); return JSON.stringify(value); }
        function decoded(value, fast) {
            mode(fast);
            try { return 'ok:' + JSON.stringify(JSON.parse(value)); }
            catch (error) { return 'error:' + error.name + ':' + error.message; }
        }
        var values = ['', 'plain text', 'quote " and slash \\', '\b\f\n\r\t',
            'Café 😀', '\u2028\u2029', '\ud800', '\udfff', '\ud800x', 'x\udfff',
            '\ud800\udc00', '\udbff\udfff', '\ud800\ud800\udc00\udfff'];
        for (var i = 0; i < 128; i++) values.push(String.fromCharCode(i));
        var mixed = '';
        for (i = 0; i < 256; i++) mixed += String.fromCharCode((i * 4051) % 65536);
        values.push(mixed);
        for (i = 0; i < values.length; i++) {
            var text = encoded(values[i], false);
            equal(encoded(values[i], true), text);
            equal(decoded(text, true), decoded(text, false));
            var nested = [values[i], {key: values[i], items: [null, true, 23]}];
            equal(encoded(nested, true), encoded(nested, false));
        }
        var inputs = ['"\\u0041\\u00e9\\uD83D\\uDE00"', '"\\/\\\\\\\""',
            '{"__proto__":{"x":1},"a":2,"a":3}', '["", "abc", "é"]',
            '"unterminated', '"bad\\q"', '"bad\n"', '"\\uX000"', '"\\u000X"',
            '{bare:1}', '{"a":}', '["a",]', '"valid" trailing'];
        var escaped = '"a\\u0041\\n\\\\\\\"z"';
        for (i = 0; i <= escaped.length; i++) inputs.push(escaped.slice(0, i));
        for (i = 0; i < inputs.length; i++) equal(decoded(inputs[i], true), decoded(inputs[i], false));
        if (quoteCalls === 0 || stringCalls === 0) throw new Error('fast paths were not used');
        mode(true);
        print('JSON strings ok');
    "#).unwrap();
    assert_eq!(
        ferroscript::execute_javascript(&artifact.wasm).unwrap(),
        "JSON strings ok\n"
    );
}
