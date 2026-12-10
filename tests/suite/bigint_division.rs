use offscript::{JavascriptOptions, compile_javascript_with_options, execute_javascript};

#[test]
fn bigint_division_and_remainder_follow_truncation_and_coercion_rules() {
    let source = r#"
      var step=0; function check(x){step++;if(!x)throw new Error('BigInt div/rem step '+step);}
      function rangeError(f){try{f();}catch(e){return e instanceof RangeError;}return false;}
      function typeError(f){try{f();}catch(e){return e instanceof TypeError;}return false;}
      check(7n/2n===3n && -7n/2n===-3n && 7n/-2n===-3n && -7n/-2n===3n);
      check(7n%2n===1n && -7n%2n===-1n && 7n%-2n===1n && -7n%-2n===-1n);
      check(0n/5n===0n && 0n%5n===0n && 5n/9n===0n && 5n%9n===5n);
      check(0xFEDCBA9876543210n%2n===0n && 0xFEDCBA9876543210n%10n===0n);
      check(9n/3n===3n && 9n%3n===0n && 123456789012345678901234567890n/10n===12345678901234567890123456789n);
      check(123456789012345678901234567890n%97n===52n);
      var originalA=-123456789012345678901234567890123456789n, originalB=9876543210987654321n;
      check(originalA/originalB===-12499999886093750001n && originalA%originalB===-5420524680542052468n);
      check(originalA===-123456789012345678901234567890123456789n && originalB===9876543210987654321n);
      check(Object(7n)/Object(2n)===3n && Object(-7n)%Object(2n)===-1n);
      check(rangeError(function(){return 1n/0n;}) && rangeError(function(){return 1n%0n;}) && rangeError(function(){return 0n/0n;}) && rangeError(function(){return 0n%0n;}));
      check(typeError(function(){return 1n/1;}) && typeError(function(){return 1/1n;}));
      check(typeError(function(){return 1n%1;}) && typeError(function(){return 1%1n;}));
      check(7/'2'===3.5 && 7%'2'===1);
      var log=''; function operand(c,v){return {valueOf:function(){log+=c;return v;}};}
      check(operand('L',7n)/operand('R',2n)===3n && log==='LR');
      log=''; check(operand('L',7n)%operand('R',2n)===1n && log==='LR');
      log=''; var bad={valueOf:function(){log+='L';throw 42;}};
      try{bad/operand('R',2n);}catch(e){check(e===42);} check(log==='L');
      var reads=0, box={get x(){reads++;return 7n;},set x(v){reads++;}};
      box.x/=2n; check(reads===2); reads=0; box.x%=2n; check(reads===2);
      function quotient(a,b){return a/b;} function rem(a,b){return a%b;}
      function sumQuotient(a,b,c){return (a+b)/c;}
      check(quotient(100n,9n)===11n && rem(100n,9n)===1n);
      check(quotient(100,9)===100/9 && rem(100,9)===1);
      check(sumQuotient(1n,2n,2n)===1n);
      check(sumQuotient(1,2,2)===1.5);
      check(typeError(function(){return sumQuotient(1n,2n,3);}));
      print('BigInt div/rem ok');
    "#;
    for (optimize_bindings, optimize_numbers, optimize_additions) in [
        (false, false, false),
        (true, false, false),
        (false, true, true),
        (true, true, false),
        (true, true, true),
    ] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_bindings,
                optimize_numbers,
                optimize_additions,
                ..Default::default()
            },
        )
        .unwrap();
        let actual = execute_javascript(&artifact.wasm).unwrap_or_else(|error| panic!(
            "bindings={optimize_bindings}, numbers={optimize_numbers}, additions={optimize_additions}: {error:#}"
        ));
        assert_eq!(
            actual, "BigInt div/rem ok\n",
            "bindings={optimize_bindings}, numbers={optimize_numbers}, additions={optimize_additions}"
        );
    }
}

#[test]
fn bigint_division_matches_node_generated_large_signed_vectors() {
    let source = include_str!("../fixtures/bigint-division-node.js");
    for (optimize_numbers, optimize_additions) in [(false, false), (true, true)] {
        let artifact = compile_javascript_with_options(
            source,
            JavascriptOptions {
                optimize_numbers,
                optimize_additions,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "BigInt division oracle ok\n",
            "numbers={optimize_numbers}, additions={optimize_additions}"
        );
    }
}

// Count scratch arrays allocated by the divider itself, excluding operand
// creation, output conversion and reporting. Both operands span multiple limbs.
#[test]
fn bigint_division_reuses_full_quotient_and_skips_remainder_quotient_scratch() {
    for (operator, expected) in [("/", "2\n16777216n\n"), ("%", "1\n0n\n")] {
        let source = format!("print(281474976710656n {operator} 16777216n);");
        let artifact =
            compile_javascript_with_options(&source, JavascriptOptions::default()).unwrap();
        let mut wat = String::new();
        let mut divider = false;
        let mut inserted_global = false;
        let mut found_divider = false;
        for line in artifact.wat.lines() {
            let text = line.trim();
            if !inserted_global && text.starts_with("(global $") {
                wat.push_str("(global $test_division_arrays (mut i32) (i32.const 0))\n");
                inserted_global = true;
            }
            if text.starts_with("(func $") {
                divider = text.starts_with("(func $fs_bigint_divmod");
                found_divider |= divider;
            }
            if divider && text == "array.new $I32Array" {
                wat.push_str("global.get $test_division_arrays\ni32.const 1\ni32.add\nglobal.set $test_division_arrays\n");
            }
            if divider && text == "return" {
                wat.push_str("global.get $test_division_arrays\nf64.convert_i32_u\ncall $new_number\ncall $create_arguments_1\ncall $log\n");
            }
            wat.push_str(line);
            wat.push('\n');
        }
        assert!(inserted_global && found_divider);
        let instrumented = wat::parse_str(wat).unwrap();
        assert_eq!(
            execute_javascript(&instrumented).unwrap(),
            expected,
            "{operator}"
        );
    }
}
