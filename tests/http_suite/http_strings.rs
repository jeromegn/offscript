
#[test]
fn slice_builtin_matches_native_oracle() {
    let artifact = offscript::http::compile_http(&format!(
        "{}\nprint(JSON.stringify(exerciseSlice()));",
        include_str!("../fixtures/bulk-builtins.js")
    ))
    .unwrap();
    let actual: serde_json::Value =
        serde_json::from_str(&offscript::execute_javascript(&artifact.wasm).unwrap()).unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-slice.expected.json")).unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn search_and_split_match_native_oracle() {
    let artifact = offscript::http::compile_http(&format!(
        "{}\nprint(JSON.stringify(exerciseStringSearch()));",
        include_str!("../fixtures/http-string-search.js")
    ))
    .unwrap();
    let actual: serde_json::Value =
        serde_json::from_str(&offscript::execute_javascript(&artifact.wasm).unwrap()).unwrap();
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-string-search.expected.json")).unwrap();
    let actual = actual.as_array().unwrap();
    let expected = expected.as_array().unwrap();
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert_eq!(actual, expected, "case {}", expected[0]);
    }
}

#[test]
fn header_and_slice_primitives_preserve_utf16_validation_and_coercion() {
    let artifact = offscript::http::compile_http(r#"
        function eq(a, b) { if (a !== b) throw new Error(a + ' != ' + b); }
        function result(fn, value) {
            try { return 'ok:' + fn(value); } catch (e) { return e.name + ':' + e.message; }
        }
        // Independent reference loops for the existing HTTP subset.
        function nameReference(name) {
            name = '' + name; if (!name.length) throw new TypeError('Empty header name');
            var out = '', extra = "!#$%&'*+-.^_`|~";
            for (var i = 0; i < name.length; i++) {
                var c = name.charCodeAt(i); if (c >= 65 && c <= 90) c += 32;
                var ch = String.fromCharCode(c);
                if (!((c >= 97 && c <= 122) || (c >= 48 && c <= 57) || extra.indexOf(ch) >= 0)) throw new TypeError('Invalid header name');
                out += ch;
            }
            return out;
        }
        function valueReference(value) {
            value = '' + value;
            for (var i = 0; i < value.length; i++) {
                var c = value.charCodeAt(i);
                if (c === 0 || c === 10 || c === 13 || c > 255) throw new TypeError('Invalid header value');
            }
            var start = 0, end = value.length, out = '';
            while (start < end && (value[start] === ' ' || value[start] === '\t')) start++;
            while (end > start && (value[end-1] === ' ' || value[end-1] === '\t')) end--;
            for (var j = start; j < end; j++) out += value[j];
            return out;
        }
        var values = ['', 'CONTENT-Type', 'x-normal', ' \t ', ' one \t two \t ',
            "!#$%&'*+-.^_`|~", '\u00e9', '\u0100', '\ud800', '\udfff', '😀'];
        for (var c = 0; c <= 256; c++) {
            values.push(String.fromCharCode(c));
            values.push('a' + String.fromCharCode(c) + 'Z');
        }
        for (var i = 0; i < values.length; i++) {
            eq(result(__fsHeaderName, values[i]), result(nameReference, values[i]));
            eq(result(__fsHeaderValue, values[i]), result(valueReference, values[i]));
        }
        var trace = '', obj = {valueOf: function () { trace += 'v'; return ' X-Name '; }};
        eq(result(__fsHeaderValue, obj), 'ok:X-Name'); eq(trace, 'v');
        trace = ''; eq(result(__fsHeaderName, obj), 'TypeError:Invalid header name'); eq(trace, 'v');
        var header = new Headers([['X-MiXeD', ' one '], ['x-mixed', '\ttwo\t']]);
        eq(header.get('X-MIXED'), 'one, two'); header.set('X-Mixed', ' three ');
        eq(header.get('x-mixed'), 'three'); header.delete('X-MIXED'); eq(header.has('x-mixed'), false);
        function referenceSlice(text, start, end) {
            text = '' + text; var length = text.length;
            start = start === undefined ? 0 : Math.trunc(+start);
            end = end === undefined ? length : Math.trunc(+end);
            if (start !== start) start = 0; if (end !== end) end = 0;
            start = start < 0 ? Math.max(length + start, 0) : Math.min(start, length);
            end = end < 0 ? Math.max(length + end, 0) : Math.min(end, length);
            var out = ''; for (var i = start; i < end; i++) out += text[i]; return out;
        }
        var texts = ['', 'abcdef', 'é\ud800😀\udfffz'];
        var indices = [undefined, NaN, -1/0, 1/0, -100, -3.8, -1, -0, 0, 1, 2.9, 4, 100];
        for (i = 0; i < texts.length; i++) for (var j = 0; j < indices.length; j++) for (var k = 0; k < indices.length; k++) {
            eq(texts[i].slice(indices[j], indices[k]), referenceSlice(texts[i], indices[j], indices[k]));
            var dynamic = texts[i].split('').join('');
            eq(dynamic.slice(indices[j], indices[k]), referenceSlice(dynamic, indices[j], indices[k]));
        }
        trace = '';
        var receiver = {toString: function () { trace += 'r'; return 'abcdef'; }};
        var start = {valueOf: function () { trace += 's'; return 1; }};
        var end = {valueOf: function () { trace += 'e'; return 4; }};
        eq(String.prototype.slice.call(receiver, start, end), 'bcd'); eq(trace, 'rse');
        // Count actual entry into the header helpers, including unchanged values.
        var nativeName = __fsNativeHeaderName, nativeValue = __fsNativeHeaderValue;
        var names = 0, vals = 0;
        __fsNativeHeaderName = function (s) { names++; return nativeName(s); };
        __fsNativeHeaderValue = function (s) { vals++; return nativeValue(s); };
        eq(__fsHeaderName('X-COUNT'), 'x-count'); eq(__fsHeaderValue(' clean '), 'clean');
        eq('test'.slice(1, 3), 'es'); eq(names, 1); eq(vals, 1);
        print('HTTP strings ok');
    "#).unwrap();
    assert_eq!(
        offscript::execute_javascript(&artifact.wasm).unwrap(),
        "HTTP strings ok\n"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn public_text_encoder_exposes_utf8_bytes_to_views_and_responses() {
    use offscript::http::{self, ServerConfig};

    let server = http::start(ServerConfig {
        source: r#"
          serve(function () {
            const encoder = new TextEncoder();
            const bytes = encoder.encode('HTML ☂');
            if (!(bytes instanceof Uint8Array)) throw new Error('expected typed bytes');
            const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
            if (view.getUint32(0) !== 0x48544d4c || bytes[6] !== 0x98)
              throw new Error('unexpected encoding');
            const result = encoder.encodeInto('OK', bytes.subarray(0, 2));
            if (result.read !== 2 || result.written !== 2) throw new Error('encodeInto');
            return new Response(bytes);
          });
        "#.into(),
        ..Default::default()
    })
    .await
    .unwrap();
    let body = reqwest::get(format!("http://{}/", server.address))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    server.shutdown().await.unwrap();
    assert_eq!(body, "OKML ☂");
}
