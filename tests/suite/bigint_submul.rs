use offscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn bigint_subtraction_and_multiplication_preserve_types_and_values() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('BigInt submul');}
      check(1n-2n===-1n && -1n- -2n===1n && -1n-2n===-3n && 1n- -2n===3n);
      check(0n-0n===0n && 0n-1n===-1n && 0n- -1n===1n && 1n-0n===1n);
      check(16777216n-1n===16777215n && -16777216n- -1n===-16777215n);
      check(281474976710656n-1n===281474976710655n && 1n-281474976710656n===-281474976710655n);
      var a=123456789012345678901234567890n,b=987654321098765432109876543210n;
      check(a-b===-864197532086419753208641975320n && b-a===864197532086419753208641975320n);
      check(a*b===121932631137021795226185032733622923332237463801111263526900n);
      check(-a*b===-121932631137021795226185032733622923332237463801111263526900n);
      check(-a* -b===121932631137021795226185032733622923332237463801111263526900n);
      check(16777217n*16777217n===281475010265089n);
      check(281474976710655n*281474976710655n===79228162514263774643590529025n);
      check(a*0n===0n && 0n* -a===0n && a*1n===a && a* -1n===-a && -1n* -a===a);
      check(a===123456789012345678901234567890n && b===987654321098765432109876543210n);
      check(Object(7n)-Object(2n)===5n && Object(7n)*Object(-2n)===-14n);
      var bad=false;try{1n-1;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{1-1n;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{1n*1;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{1*1n;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{1n-'1';}catch(e){bad=e instanceof TypeError;}check(bad);
      check(5-'2'===3 && 5*'2'===10);
      var log='',l={valueOf:function(){log+='L';return 7n;}},r={valueOf:function(){log+='R';return 2n;}};
      check(l-r===5n && log==='LR');log='';check(l*r===14n && log==='LR');
      log='';l.valueOf=function(){log+='L';throw 42;};bad=false;
      try{l*r;}catch(e){bad=e===42;}check(bad && log==='L');
      var accesses='',stored=7n,o={get value(){accesses+='G';return stored;},set value(v){accesses+='S';stored=v;}};
      o.value-=2n;check(stored===5n && accesses==='GS');accesses='';o.value*=3n;check(stored===15n && accesses==='GS');
      function subtract(x,y){return x-y;}function multiply(x,y){return x*y;}
      function sumProduct(x,y,z){return (x+y)*z;}function productNumber(x,y){return (x+y)*2;}
      function chain(a,b,c,d){return a*b+c*d;}
      check(subtract(7n,2n)===5n && multiply(7n,2n)===14n && subtract(7,2)===5 && multiply(7,2)===14);
      check(sumProduct(1n,2n,3n)===9n && sumProduct(1,2,3)===9);
      bad=false;try{productNumber(1n,2n);}catch(e){bad=e instanceof TypeError;}check(bad);
      check(chain(1n,2n,3n,4n)===14n && chain(1,2,3,4)===14);
      bad=false;try{chain(1n,2n,3,4);}catch(e){bad=e instanceof TypeError;}check(bad);
      log='';function operand(letter,value){return {valueOf:function(){log+=letter;return value;}};}
      check(chain(operand('A',1n),operand('B',2n),operand('C',3n),operand('D',4n))===14n && log==='ABCD');
      log='';bad=false;try{chain(operand('A',1n),operand('B',2n),operand('C',3),operand('D',4));}catch(e){bad=e instanceof TypeError;}
      check(bad && log==='ABCD');
      log='';l.valueOf=function(){log+='L';throw 42;};bad=false;
      try{chain(l,operand('B',2n),operand('C',3n),operand('D',4n));}catch(e){bad=e===42;}check(bad && log==='L');
      print('BigInt submul ok');
    "#;
    for (optimize_bindings, optimize_numbers, optimize_additions) in [
        (false, false, false), (true, false, false),
        (false, true, true), (true, true, false), (true, true, true),
    ] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, optimize_numbers, optimize_additions, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "BigInt submul ok\n",
            "bindings={optimize_bindings}, numbers={optimize_numbers}, additions={optimize_additions}");
    }
}

#[test]
fn bigint_submul_matches_independent_large_value_oracle() {
    // Expected results were generated independently with Node BigInt for
    // zero, limb boundaries, large magnitudes, and both operand signs.
    let source = include_str!("../fixtures/bigint-submul.js");
    for (optimize_numbers, optimize_additions) in [(false, false), (true, true)] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_numbers, optimize_additions, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "BigInt submul oracle ok\n",
            "numbers={optimize_numbers}, additions={optimize_additions}");
    }
}
