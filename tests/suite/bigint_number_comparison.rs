use offscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn mixed_relational_comparisons_are_exact_and_preserve_coercion_order() {
    let source = r#"
      function check(ok){if(!ok) throw new Error('BigInt Number comparison');}
      check(10n<11 && 11>10n && 10n<=10 && 10>=10n);
      check(!(10n>11) && !(11<10n) && !(10n<10) && !(10>10n));
      check(9007199254740993n>9007199254740992 && 9007199254740992<9007199254740993n);
      check(9007199254740993n>9007199254740993 && 9007199254740993<9007199254740993n);
      check(9007199254740992n===9007199254740992n && 9007199254740992n<=9007199254740992);
      check(-9007199254740993n < -9007199254740992 && -9007199254740992 > -9007199254740993n);
      check(16777216n<16777216.5 && 16777216.5>16777216n);
      check(-16777216n > -16777216.5 && -16777216.5 < -16777216n);
      check(0n < Number.MIN_VALUE && -Number.MIN_VALUE < 0n);
      check(0n<=0 && 0n>=-0 && 0<=0n && -0>=0n && !(0n<0) && !(0n> -0));
      check(1n<Infinity && Infinity>1n && -Infinity< -1n && -1n> -Infinity);
      check(!(1n>Infinity) && !(Infinity<1n) && !(-Infinity> -1n) && !(-1n< -Infinity));
      check(!(0n<NaN) && !(0n<=NaN) && !(0n>NaN) && !(0n>=NaN));
      check(!(NaN<0n) && !(NaN<=0n) && !(NaN>0n) && !(NaN>=0n));
      var max=179769313486231570814527423731704356798070567525844996598917476803157260780028538760589558632766878171540458953514382464234321326889464182768467546703537516986049910576551282076245490090389328944075868508455133942304583236903222948165808559332123348274797826204144723168738177180919299881250404026184124858368n;
      var above=179769313486231570814527423731704356798070567525844996598917476803157260780028538760589558632766878171540458953514382464234321326889464182768467546703537516986049910576551282076245490090389328944075868508455133942304583236903222948165808559332123348274797826204144723168738177180919299881250404026184124858369n;
      var huge=179769313486231590772930519078902473361797697894230657273430081157732675805500963132708477322407536021120113879871393357658789768814416622492847430639474124377767893424865485276302219601246094119453082952085005768838150682342462881473913110540827237163350510684586298239947245938479716304835356329624224137216n;
      var larger=46020944252475287237870212884199033180620210660923048261998100776379565006208246561973370194536329221406749153247076699560650180816490655358168942243705375840708580716765564230733368217919000094579989235733761476822566574679670497657321756298451772713817730735254092349426494960250807374037851220383801379127296n;
      check(max<=Number.MAX_VALUE && max>=Number.MAX_VALUE && !(max<Number.MAX_VALUE));
      check(above>Number.MAX_VALUE && Number.MAX_VALUE<above && huge>Number.MAX_VALUE);
      check(larger>Number.MAX_VALUE && -larger< -Number.MAX_VALUE);
      check(-above< -Number.MAX_VALUE && -Number.MAX_VALUE> -above && -huge< -Number.MAX_VALUE);
      var log='', left={valueOf:function(){log+='L';return 5n;}},right={valueOf:function(){log+='R';return 5.5;}};
      check(left<right && log==='LR');log='';check(!(left>right) && log==='LR');
      log='';check(left<=right && log==='LR');log='';check(!(left>=right) && log==='LR');
      log='';var thrown=false;left.valueOf=function(){log+='L';throw 42;};
      try{left>right;}catch(e){thrown=e===42;}check(thrown && log==='L');
      print('BigInt Number comparison ok');
    "#;
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(),
            "BigInt Number comparison ok\n", "optimize_bindings={optimize_bindings}");
    }
}

#[test]
fn mixed_comparisons_match_independent_edge_case_oracle() {
    // The expected masks were generated with Node for values adjacent to the
    // truncation of each finite Number, including subnormals and MAX_VALUE.
    let source = include_str!("../fixtures/bigint-number-comparison.js");
    for optimize_bindings in [false, true] {
        let artifact = compile_javascript_with_options(source, JavascriptOptions {
            optimize_bindings, ..Default::default()
        }).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(),
            "mixed comparison oracle ok\n", "optimize_bindings={optimize_bindings}");
    }
}
