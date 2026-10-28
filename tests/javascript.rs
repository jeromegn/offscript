use ferroscript::{compile_javascript, execute_javascript};

fn run_both(source: &str, expected: &str) {
    for optimize_bindings in [false, true] {
        let artifact = ferroscript::compile_javascript_with_options(
            source,
            ferroscript::JavascriptOptions {
                optimize_bindings,
                ..Default::default()
            },
        )
        .expect("compile JavaScript");
        let output = execute_javascript(&artifact.wasm).expect("execute JavaScript");
        assert_eq!(output, expected, "optimize_bindings={optimize_bindings}");
    }
}

#[test]
fn javascript_constructor_prototype_and_return_values() {
    run_both(
        r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        var Class = { create: function () {
            return function () { this.initialize.apply(this, arguments); };
        }};
        var C = Class.create();
        C.prototype = { initialize: function (n) { this.n = n; } };
        var c = new C(42);
        eq(c.n, 42); eq(Object.getPrototypeOf(c), C.prototype);
        var original = { value: 1 }, replacement = { value: 2 };
        function Changes() {
            eq(this.value, 1);
            Changes.prototype = replacement;
        }
        Changes.prototype = original;
        eq(Object.getPrototypeOf(new Changes()), original);
        var returned = Object.create(replacement);
        function Returns() { return returned; }
        Returns.prototype = original;
        eq(new Returns(), returned); eq(Object.getPrototypeOf(returned), replacement);
        function ReturnsArray() { return [7]; }
        var a = new ReturnsArray(); eq(a[0], 7); eq(a.join(), "7");
        function ReturnsFunction() { return function () { return 9; }; }
        var f = new ReturnsFunction(); eq(f(), 9);
        function Primitive() { this.n = 3; return 10; }
        Primitive.prototype = original;
        var p = new Primitive(); eq(p.n, 3); eq(p.value, 1);
        Primitive.prototype = 123;
        eq(Object.getPrototypeOf(new Primitive()), Object.prototype);
        Primitive.prototype = null;
        eq(Object.getPrototypeOf(new Primitive()), Object.prototype);
        print("constructors ok");
        "#,
        "constructors ok\n",
    );
}

#[test]
fn javascript_primitive_and_numeric_coercion() {
    run_both(include_str!("fixtures/coercion.js"), "coercions ok\n");
}

#[test]
fn javascript_numeric_array_access_and_updates() {
    run_both(
        include_str!("fixtures/array-numbers.js"),
        "array numbers ok\n",
    );
}

#[test]
fn javascript_binding_captures_and_hoisting() {
    run_both(
        r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        function make(start) {
            var value = start;
            function read() { return value; }
            function add(n) { value += n; return read(); }
            function middle() {
                var offset = 3;
                return function () {
                    return function () { value += offset; return read(); };
                };
            }
            return [read, add, middle()()];
        }
        var a = make(10), b = make(100);
        eq(a[1](2), 12); eq(a[0](), 12); eq(b[0](), 100);
        eq(a[2](), 15); eq(b[1](1), 101); eq(a[0](), 15);
        function parameter(x) { var x; var x; return x; }
        eq(parameter(9), 9);
        function noInitializer() { var x = 7; var x; return x; }
        eq(noInitializer(), 7);
        function explicitUndefined() { var x = 7; var x = undefined; return x; }
        eq(explicitUndefined(), undefined);
        function early() { return x; if (false) { var x = 12; } }
        eq(early(), undefined);
        function declarationWins(f) {
            var f;
            function f() { return 42; }
            return f();
        }
        eq(declarationWins(9), 42);
        function recursive(n) {
            function even(n) { return n === 0 || odd(n - 1); }
            function odd(n) { return n !== 0 && even(n - 1); }
            return even(n);
        }
        eq(recursive(10), true); eq(recursive(9), false);
        function shadow(x) {
            return function (x) { return function () { return x; }; }(27);
        }
        eq(shadow(12)(), 27);
        print("bindings ok");
    "#,
        "bindings ok\n",
    );
}

#[test]
fn javascript_binding_loops_and_fallback_boundaries() {
    run_both(
        r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        function loop() {
            var callbacks = [], sum = 0;
            for (var i = 0; i < 5; i++) {
                callbacks[i] = function () { return i; };
                if (i === 1) continue;
                if (i === 3) break;
                sum += i;
            }
            eq(sum, 2); eq(callbacks[0](), 3); eq(callbacks[2](), 3);
            return i;
        }
        eq(loop(), 3);
        function boundary() {
            var shared = 10;
            function fallback(n) {
                let delta = n;
                shared += delta;
                return function () { shared += delta; return shared; };
            }
            var f = fallback(2);
            eq(shared, 12); eq(f(), 14); eq(shared, 14);
            return shared;
        }
        eq(boundary(), 14);
        function argumentsObject(x) { return arguments[0] + arguments.length; }
        eq(argumentsObject(8, 10), 10);
        function catches() {
            var shared = 0;
            function fallback() {
                try { shared++; throw 4; } catch (e) { shared += e; }
            }
            fallback();
            return shared;
        }
        eq(catches(), 5);
        var sideEffects = 0;
        function unused(x) { return 1; }
        eq(unused(++sideEffects), 1); eq(sideEffects, 1);
        function unknown() { return typeof missingBinding; }
        eq(unknown(), "undefined");
        print("boundaries ok");
    "#,
        "boundaries ok\n",
    );
}

#[test]
fn javascript_binding_errors_remain_observable() {
    for source in [
        "function read() { return missingBinding; } read();",
        "function write() { const fixed = 1; fixed = 2; } write();",
    ] {
        for optimize_bindings in [false, true] {
            let artifact = ferroscript::compile_javascript_with_options(
                source,
                ferroscript::JavascriptOptions {
                    optimize_bindings,
                    ..Default::default()
                },
            )
            .unwrap();
            assert!(execute_javascript(&artifact.wasm).is_err(), "{source}");
        }
    }
}

fn run(source: &str) -> String {
    let artifact = compile_javascript(source).expect("compile JavaScript");
    execute_javascript(&artifact.wasm).expect("execute JavaScript")
}

#[test]
fn truthiness_preserves_values_short_circuits_and_loop_evaluation() {
    run_both(
        r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error('truthiness mismatch');
        }
        var coerced = 0;
        var object = {
            valueOf: function () { coerced++; return 0; },
            toString: function () { coerced++; return ''; }
        };
        var values = [undefined, null, false, 0, -0, NaN, '', String.fromCharCode(),
            true, 1, -1, Infinity, -Infinity, 'x', '\u0000', String.fromCharCode(121),
            [], object, function () {}, Symbol('truthy')];
        var evaluated = 0;
        function rhs() { evaluated++; return 17; }
        for (var i = 0; i < values.length; i++) {
            var value = values[i], expected = i >= 8;
            eq(Boolean(value), expected);
            eq(!value, !expected);
            eq(!!value, expected);
            eq(value ? 1 : 0, expected ? 1 : 0);
            var before = evaluated;
            value && rhs();
            eq(evaluated - before, expected ? 1 : 0);
            before = evaluated;
            value || rhs();
            eq(evaluated - before, expected ? 0 : 1);
            if (expected) { eq(value && object, object); eq(value || object, value); }
            var reads = 0, iterations = 0;
            function condition() { reads++; return reads === 1 ? value : false; }
            for (; condition(); ) { iterations++; }
            eq(iterations, expected ? 1 : 0); eq(reads, expected ? 2 : 1);
            reads = 0; iterations = 0;
            while (condition()) { iterations++; }
            eq(iterations, expected ? 1 : 0); eq(reads, expected ? 2 : 1);
            reads = 0; iterations = 0;
            do { iterations++; } while (condition());
            eq(iterations, expected ? 2 : 1); eq(reads, expected ? 2 : 1);
        }
        eq(coerced, 0);
        print('truthiness ok');
        "#,
        "truthiness ok\n",
    );
}

#[test]
fn javascript_expression_values_and_evaluation_order() {
    assert_eq!(
        run(r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        var count = 0;
        false && count++;
        true || count++;
        NaN && count++;
        "" && count++;
        eq(count, 0);
        eq(false || ++count, 1);
        eq(true && ++count, 2);
        var a = [0, 0], i = 0, value;
        value = a[i] = ++i;
        eq(value, 1); eq(a[0], 1); eq(a[1], 0);
        i = 0; value = a[i++] += 3;
        eq(value, 4); eq(i, 1); eq(a[0], 4);
        function checkGlobalThis() { return this === globalThis; }
        eq(checkGlobalThis(), true);
        eq(a === a, true); eq(a === [4, 0], false);
        var object = {}; eq(object === object, true); eq(object === {}, false);
        eq(object == object, true); eq(object != object, false); eq(object == {}, false);
        eq(a == a, true); eq(a == [4, 0], false);
        var called = 0;
        var identity = { valueOf: function () { called++; return 4; } };
        eq(identity == identity, true); eq(identity == {}, false); eq(called, 0);
        eq(identity == 4, true); eq(called, 1);
        function f() {} function g() {}
        eq(f == f, true); eq(f == g, false);
        var symbol = Symbol();
        eq(symbol == symbol, true); eq(symbol == Symbol(), false);
        eq(symbol === null, false); eq(undefined === symbol, false);
        eq(symbol !== 1, true); eq("x" !== symbol, true);
        eq("a"[Symbol.split], undefined);
        var j;
        for (i = 0, j = 0; i < 3; i++, j += 2) { (count = i); }
        eq(j, 6); eq(count, 2);
        eq(~0, -1); eq(~~(-3.9), -3);
        eq(4294967295 | 0, -1); eq(4294967296 | 0, 0);
        eq(-1 >>> 0, 4294967295); eq(NaN | 0, 0);
        eq((1 / 0) | 0, 0); eq("12" | 0, 12);
        value = -1; value >>>= 0; eq(value, 4294967295);
        eq(5.5 % 2, 1.5); eq(-5.5 % 2, -1.5); eq(5.5 % -2, 1.5);
        eq("5.5" % "2", 1.5); eq(1 / (-4 % 2), -1 / 0);
        eq(1 / (-0 % 2), -1 / 0); eq(7 % (1 / 0), 7);
        eq(5e-324 % 1e-323, 5e-324); eq(1.5e-323 % 1e-323, 5e-324);
        eq(1e308 % 3, 2); eq(5.5 % 1e-300, 9.297525904218413e-301);
        var invalid = 1 % 0; eq(invalid !== invalid, true);
        invalid = (1 / 0) % 2; eq(invalid !== invalid, true);
        var order = "";
        var left = { valueOf: function () { order += "l"; return 5.5; } };
        var right = { valueOf: function () { order += "r"; return 2; } };
        eq(left % right, 1.5); eq(order, "lr");
        print("expressions ok");
    "#),
        "expressions ok\n"
    );
}

#[test]
fn javascript_clock_math_and_score_formatting() {
    assert_eq!(
        run(r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        var start = new Date();
        if (!(Date.now() > 1700000000000)) throw new Error("Invalid wall clock");
        if (!(new Date() - start >= 0)) throw new Error("Invalid elapsed time");
        eq(+new Date(1234), 1234);
        eq(Math.log(1), 0); eq(Math.pow(2, 10), 1024);
        eq(Math.max(), -1 / 0); eq(Math.max(-3, "2", true), 2);
        eq(1 / Math.max(-0, 0), 1 / 0); eq(1 / Math.max(0, -0), 1 / 0);
        eq(1 / Math.max(-0, -0), -1 / 0);
        var effects = "";
        var value = { valueOf: function () { effects += "v"; return 5; } };
        var nan = Math.max(NaN, value); eq(nan !== nan, true); eq(effects, "v");
        var threw = false;
        try { Math.max(NaN, Symbol()); } catch (error) { threw = true; }
        eq(threw, true);
        eq((2.5).toFixed(0), "3"); eq((-2.5).toFixed(0), "-3");
        eq((1.125).toFixed(2), "1.13"); eq((0).toFixed(2), "0.00");
        eq((12.345).toPrecision(3), "12.3");
        eq((0.0000001234).toPrecision(3), "1.23e-7");
        eq((12345).toPrecision(3), "1.23e+4");
        print("host facilities ok");
    "#),
        "host facilities ok\n"
    );
}

#[test]
fn javascript_date_has_an_unforgeable_internal_brand() {
    run_both(
        r#"
        function check(value, label) { if (!value) throw new Error("Date brand: " + label); }
        var date = new Date(1234);
        check(Object.keys(date).length === 0, "internal time storage is not an own property");
        check(Date.name === "Date", "Date constructor name");
        check(Date.length === 7, "Date constructor length");
        var dateName = Object.getOwnPropertyDescriptor(Date, "name");
        var dateLength = Object.getOwnPropertyDescriptor(Date, "length");
        var datePrototype = Object.getOwnPropertyDescriptor(Date, "prototype");
        check(dateName.value === "Date" && !dateName.writable && !dateName.enumerable && dateName.configurable &&
          dateLength.value === 7 && !dateLength.writable && !dateLength.enumerable && dateLength.configurable,
          "Date constructor name and length descriptors");
        check(datePrototype.value === Date.prototype && !datePrototype.writable &&
          !datePrototype.enumerable && !datePrototype.configurable && Date.prototype.constructor === Date,
          "Date constructor prototype descriptor and identity");
        var nowMethod = Date.now;
        var nowDescriptor = Object.getOwnPropertyDescriptor(Date, "now");
        var nowName = Object.getOwnPropertyDescriptor(nowMethod, "name");
        var nowLength = Object.getOwnPropertyDescriptor(nowMethod, "length");
        check(nowMethod.name === "now" && nowMethod.length === 0 &&
          !Object.prototype.hasOwnProperty.call(nowMethod, "prototype") &&
          nowDescriptor.writable && !nowDescriptor.enumerable && nowDescriptor.configurable,
          "Date.now metadata, nonconstructibility and descriptor");
        check(nowName.value === "now" && !nowName.writable && !nowName.enumerable && nowName.configurable &&
          nowLength.value === 0 && !nowLength.writable && !nowLength.enumerable && nowLength.configurable,
          "Date.now name and length descriptors");
        date.__ferroscriptTime = 9;
        check(date.valueOf() === 1234 && date.getTime() === 1234 && +date === 1234,
          "a forged public property cannot change the internal time value");
        function throwsTypeError(fn) {
          try { fn(); } catch (error) { return error instanceof TypeError; }
          return false;
        }
        check(throwsTypeError(function () { new nowMethod(); }), "Date.now rejects construction");
        check(Date.prototype.valueOf.name === "valueOf" && Date.prototype.valueOf.length === 0 &&
          !Object.prototype.hasOwnProperty.call(Date.prototype.valueOf, "prototype"),
          "valueOf method metadata and nonconstructibility");
        check(Date.prototype.getTime.name === "getTime" && Date.prototype.getTime.length === 0 &&
          !Object.prototype.hasOwnProperty.call(Date.prototype.getTime, "prototype"),
          "getTime method metadata and nonconstructibility");
        check(throwsTypeError(function () { new Date.prototype.valueOf(); }) &&
          throwsTypeError(function () { new Date.prototype.getTime(); }),
          "Date methods reject construction");
        check(new Date(1234.9).valueOf() === 1234 && new Date(-1234.9).valueOf() === -1234,
          "Date constructor truncates fractional milliseconds toward zero");
        check(1 / new Date(-0).valueOf() === Infinity &&
          1 / new Date(-0.5).valueOf() === Infinity,
          "TimeClip normalizes zero results to positive zero");
        check(new Date(8640000000000000).valueOf() === 8640000000000000 &&
          new Date(-8640000000000000).valueOf() === -8640000000000000,
          "Date constructor accepts both TimeClip boundaries");
        check(new Date(Infinity).valueOf() !== new Date(Infinity).valueOf() &&
          new Date(8640000000000001).valueOf() !== new Date(8640000000000001).valueOf(),
          "Date constructor clips infinities and out-of-range values to NaN");
        var forged = Object.create(Date.prototype);
        forged.__ferroscriptTime = 1234;
        check(throwsTypeError(function () { Date.prototype.valueOf.call(forged); }),
          "prototype lookalike has no Date brand");
        check(throwsTypeError(function () { Date.prototype.getTime.call({__ferroscriptTime: 1234}); }),
          "plain object has no Date brand");
        check(throwsTypeError(function () { Date.prototype.valueOf.call(Object(1234)); }) &&
          throwsTypeError(function () { Date.prototype.valueOf.call(Object(NaN)); }),
          "boxed Numbers are not Dates despite internal value storage");
        var invalidDate = new Date(NaN);
        check(invalidDate.valueOf() !== invalidDate.valueOf() &&
          Date.prototype.valueOf.call(invalidDate) !== Date.prototype.valueOf.call(invalidDate),
          "invalid Date remains branded while retaining NaN time value");
        if (typeof Proxy === "function") {
          var proxy = new Proxy(date, {});
          check(throwsTypeError(function () { Date.prototype.valueOf.call(proxy); }),
            "proxy around a Date is not itself branded");
        }
        check(__es.date_record_set === undefined && __es.date_record_get === undefined && __es.date_record_update === undefined,
          "registration helpers are removed before guest code runs");
        print("Date internal brand ok");
        "#,
        "Date internal brand ok\n",
    );
}

#[test]
fn javascript_string_separator_split() {
    run_both(
        r#"
        function eq(actual, expected) {
            if (actual !== expected) throw new Error("Expected " + expected + ", got " + actual);
        }
        eq("5,5".split(",").join("|"), "5|5");
        eq("--a----b--".split("--").join("|"), "|a||b|");
        eq("abc".split("x").join("|"), "abc");
        eq("".split(",").length, 1); eq("".split("").length, 0);
        eq("abc".split("").join("|"), "a|b|c");
        eq("abc".split("", 2).join("|"), "a|b");
        eq("a,b,c".split(",", 2).join("|"), "a|b");
        eq("a,b".split(",", 0).length, 0);
        eq("a,b".split(",", 4294967296).length, 0);
        eq("a,b".split(",", -1).length, 2);
        eq("a,b".split().join("|"), "a,b");
        eq("nullXnull".split(null).join("|"), "|X|");
        eq(String.prototype.split.call(123, 2).join("|"), "1|3");
        eq("\uD83D\uDE00".split("").length, 2);
        var trace = "";
        var receiver = { toString: function () { trace += "r"; return "a,b"; } };
        var separator = { toString: function () { trace += "s"; return ","; } };
        var limit = { valueOf: function () { trace += "l"; return 0; } };
        eq(String.prototype.split.call(receiver, separator, limit).length, 0);
        eq(trace, "rls");
        var custom = {};
        custom[Symbol.split] = function (text, limit) {
            eq(this, custom); eq(text, receiver); eq(limit, 7); return 42;
        };
        eq(String.prototype.split.call(receiver, custom, 7), 42);
        eq(trace, "rls");
        var threw = false;
        try { "x".split(Symbol(), 0); } catch (error) { threw = true; }
        eq(threw, true);
        custom[Symbol.split] = {};
        threw = false;
        try { "x".split(custom); } catch (error) { threw = true; }
        eq(threw, true);
        print("split ok");
        "#,
        "split ok\n",
    );
}

#[test]
fn javascript_remainder_matches_f64_across_exponents() {
    // Cross-check the runtime's binary long division against the host's fmod,
    // including subnormals, very large quotients, and both operand signs.
    let mut seed = 0x7b91_4e2d_983a_c605_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        f64::from_bits(seed & 0xffef_ffff_ffff_ffff)
    };
    let mut source = String::from("function rem(a, b) { return a % b; }\n");
    for index in 0..128 {
        let left = next();
        let right = next();
        assert!(left.is_finite() && right.is_finite() && right != 0.0);
        let expected = left % right;
        source.push_str(&format!(
            "if (rem({left:e}, {right:e}) !== {expected:e}) throw new Error('remainder {index}');\n"
        ));
        if expected == 0.0 {
            let sign = if expected.is_sign_negative() {
                "-1"
            } else {
                "1"
            };
            source.push_str(&format!(
                "if (1 / rem({left:e}, {right:e}) !== {sign} / 0) throw new Error('zero {index}');\n"
            ));
        }
    }
    source.push_str("print('remainders ok');");
    assert_eq!(run(&source), "remainders ok\n");
}

#[test]
fn javascript_errors_are_not_successful_runs() {
    let artifact = compile_javascript("throw new Error('intentional failure');").unwrap();
    let error = execute_javascript(&artifact.wasm).unwrap_err().to_string();
    assert!(error.contains("intentional failure"), "{error}");
}

#[test]
#[ignore = "runs the full stock benchmark; use --release --ignored --nocapture"]
fn stock_navier_reaches_checksum_and_reports_a_score() {
    // The benchmark is an exact upstream copy. These assertions run after its
    // complete, unchanged harness, outside the guest's timed region.
    let source = format!(
        "{}\n{}",
        include_str!("../vendor/javascript-zoo/bench/navier-stokes.js"),
        r#"
        if (!success || nsFrameCounter < 17 || globalThis.result !== 77 || BenchmarkSuite.scores.length !== 1) {
            throw new Error("Stock Navier audit failed");
        }
        print("audit: frames=" + nsFrameCounter + ", checksum=" + globalThis.result);
        "#
    );
    let output = run(&source);
    let mut lines = output.lines();
    let score: f64 = lines
        .next()
        .unwrap()
        .strip_prefix("NavierStokes: ")
        .unwrap()
        .parse()
        .unwrap();
    assert!(score.is_finite() && score > 0.0);
    let audit = lines.next().unwrap();
    assert!(audit.starts_with("audit: frames="), "{output}");
    assert!(audit.ends_with(", checksum=77"), "{output}");
    assert!(lines.next().is_none(), "{output}");
    println!("{output}");
}
