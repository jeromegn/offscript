use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn bigint_wrappers_and_builtin_methods_preserve_brand_and_radix() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('BigInt boxing');}
      var zero=Object(0n), negative=Object(-255n), again=Object(0n);
      check(typeof zero==='object' && zero!==again && Object(zero)===zero);
      check(Object.getPrototypeOf(zero)===BigInt.prototype && zero instanceof BigInt);
      check(Object.prototype.hasOwnProperty.call(zero,'constructor')===false);
      check(Object.getOwnPropertyNames(zero).length===0);
      check(BigInt.prototype.constructor===BigInt);
      var d=Object.getOwnPropertyDescriptor(BigInt,'prototype');
      check(d.value===BigInt.prototype && !d.writable && !d.enumerable && !d.configurable);
      d=Object.getOwnPropertyDescriptor(BigInt.prototype,'constructor');
      check(d.value===BigInt && d.writable && !d.enumerable && d.configurable);
      var valueOf=BigInt.prototype.valueOf;
      d=Object.getOwnPropertyDescriptor(BigInt.prototype,'valueOf');
      check(d.value===valueOf && d.writable && !d.enumerable && d.configurable);
      d=Object.getOwnPropertyDescriptor(valueOf,'length');check(d.value===0 && !d.writable && !d.enumerable && d.configurable);
      d=Object.getOwnPropertyDescriptor(valueOf,'name');check(d.value==='valueOf' && !d.writable && !d.enumerable && d.configurable);
      check(valueOf.call(1n)===1n && valueOf.call(zero)===0n && valueOf.call(negative)===-255n);
      var coercions=0, overridden=Object(1n);
      overridden.valueOf=function(){coercions++;return 7n;};
      overridden.toString=function(){throw new Error('wrong coercion order');};
      check(BigInt(overridden)===7n && coercions===1);
      var bad=[undefined,null,false,1,'1',Symbol(),{},Object(1),BigInt.prototype,Object.create(negative)];
      for(var i=0;i<bad.length;i++){
        var rejected=false;try{valueOf.call(bad[i]);}catch(e){rejected=e instanceof TypeError;}check(rejected);
      }
      var rejected=false;try{new valueOf();}catch(e){rejected=e instanceof TypeError;}check(rejected);
      rejected=false;try{new BigInt(1);}catch(e){rejected=e instanceof TypeError;}check(rejected);
      check(Object.prototype.toString.call(zero)==='[object BigInt]');
      check((0n).toString()==='0' && zero.toString()==='0' && negative.toString()==='-255');
      check((255n).toString(16)==='ff' && negative.toString(2)==='-11111111');
      check((35n).toString(36.9)==='z' && (12345678901234567890n).toString(36)==='2lsohxawjui8i');
      var large=57896044618658097711785492504343953926758449121832627698630026571846688276757n;
      var bases=[2,3,10,16,27,36], expected=[
        '1000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001011100111000001110100110100101011000000001010111111110110001011010101011011111101000110010100010101110001110011000000100010101',
        '21221122120122222122111102102022200000222110021112111220122201212220210112102122100102022011110022122102111222021111012102010021122210200022022112110101020012222',
        '57896044618658097711785492504343953926758449121832627698630026571846688276757',
        '800000000000000000000000000000005ce0e9a56015fec5aadfa328ae398115',
        '7phfhqhdbb8i0qc7edohjnolebh9b84c8hbdq7d5b37hli88eca65q',
        '36ukv65j19b11mbvjyfui963va4w8ebhinrslzq3xskdemmbdh'
      ];
      for(var repeat=0;repeat<2;repeat++) for(var j=0;j<bases.length;j++){
        check(large.toString(bases[j])===expected[j]);
        check((-large).toString(bases[j])==='-'+expected[j]);
      }
      check(large===57896044618658097711785492504343953926758449121832627698630026571846688276757n);
      var called=0, radix={valueOf:function(){called++;return 16;}};
      check(negative.toString(radix)==='-ff' && called===1);
      var str=BigInt.prototype.toString;
      d=Object.getOwnPropertyDescriptor(str,'length');check(d.value===0 && !d.writable && !d.enumerable && d.configurable);
      d=Object.getOwnPropertyDescriptor(str,'name');check(d.value==='toString' && !d.writable && !d.enumerable && d.configurable);
      rejected=false;try{str.call({},radix);}catch(e){rejected=e instanceof TypeError;}check(rejected && called===1);
      var invalid=[null,0,1,37,Infinity,-Infinity,NaN];
      for(var i=0;i<invalid.length;i++){
        rejected=false;try{str.call(1n,invalid[i]);}catch(e){rejected=e instanceof RangeError;}check(rejected);
      }
      rejected=false;try{str.call(1n,1n);}catch(e){rejected=e instanceof TypeError;}check(rejected);
      Object.setPrototypeOf(zero,null);check(valueOf.call(zero)===0n);
      print('bigint boxing ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "bigint boxing ok\n",
            "optimize_bindings={optimize_bindings}");
    }
}
