use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn bigint_addition_and_updates_preserve_values_and_coercion() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('BigInt addition');}
      check(0n+0n===0n && 1n+0n===1n && 0n+ -1n===-1n);
      check(16777215n+1n===16777216n && 281474976710655n+1n===281474976710656n);
      check(-16777215n+ -1n===-16777216n && -281474976710655n+ -1n===-281474976710656n);
      check(281474976710656n+ -1n===281474976710655n && -281474976710656n+1n===-281474976710655n);
      check(1n+ -281474976710656n===-281474976710655n && -1n+281474976710656n===281474976710655n);
      check(281474976710656n+ -281474976710656n===0n && !(281474976710656n+ -281474976710656n));
      var original=281474976710655n, alias=original, neg=-original;
      check(original+1n===281474976710656n && original===alias && neg===-281474976710655n);
      check(Object(3n)+Object(-1n)===2n && 'v'+3n==='v3' && 3n+'v'==='3v');
      var bad=false;try{1n+1;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{1+1n;}catch(e){bad=e instanceof TypeError;}check(bad);
      bad=false;try{Symbol()+'x';}catch(e){bad=e instanceof TypeError;}check(bad);
      var log='', l={valueOf:function(){log+='L';return 3n;}}, r={valueOf:function(){log+='R';return 4n;}};
      check(l+r===7n && log==='LR');log='';
      l.valueOf=function(){log+='L';throw 42;};bad=false;
      try{l+r;}catch(e){bad=e===42;}check(bad && log==='L');
      var x=16777215n, old=x++;check(old===16777215n && x===16777216n);
      check(++x===16777217n && x--===16777217n && --x===16777215n);
      x=0n;check(x--===0n && x===-1n && ++x===0n);
      x='2';old=x++;check(old===2 && typeof old==='number' && x===3);
      var calls=0; x={valueOf:function(){calls++;return 9n;}};
      old=x++;check(old===9n && x===10n && calls===1);
      calls=0;x={valueOf:function(){calls++;return 9n;}};
      check(++x===10n && calls===1);calls=0;
      x={valueOf:function(){calls++;return 9n;}};x++;check(x===10n && calls===1);
      var accesses='', stored, n=0, o={get value(){accesses+='G';return {valueOf:function(){accesses+='V';return 4n;}};},set value(v){accesses+='S';stored=v;}};
      old=o[(n++,'value')]++;check(old===4n && stored===5n && n===1 && accesses==='GVS');
      var writes=0, badTarget={get value(){return Symbol();},set value(v){writes++;}};
      bad=false;try{badTarget.value++;}catch(e){bad=e instanceof TypeError;}check(bad && writes===0);
      print('BigInt addition ok');
    "#;
    for (optimize_bindings, optimize_numbers, optimize_additions) in [
        (false, false, false), (true, false, false),
        (false, true, true), (true, true, false), (true, true, true),
    ] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, optimize_numbers, optimize_additions, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "BigInt addition ok\n",
            "bindings={optimize_bindings}, numbers={optimize_numbers}, additions={optimize_additions}");
    }
}
