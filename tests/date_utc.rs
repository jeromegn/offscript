use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_utc_calendar_normalization_coercion_and_metadata() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.UTC: ' + message); }
      var utc = Date.UTC;
      check(typeof utc === 'function' && utc.name === 'UTC' && utc.length === 7, 'function metadata');
      var descriptor = Object.getOwnPropertyDescriptor(Date, 'UTC');
      check(descriptor.writable && !descriptor.enumerable && descriptor.configurable, 'static descriptor');
      var nameDescriptor = Object.getOwnPropertyDescriptor(utc, 'name');
      var lengthDescriptor = Object.getOwnPropertyDescriptor(utc, 'length');
      check(nameDescriptor.value === 'UTC' && !nameDescriptor.writable && !nameDescriptor.enumerable && nameDescriptor.configurable,
        'name property attributes');
      check(lengthDescriptor.value === 7 && !lengthDescriptor.writable && !lengthDescriptor.enumerable && lengthDescriptor.configurable,
        'length property attributes');
      check(utc(1970, 0, 1) === 0 && utc(2000, 0, 1) === 946684800000, 'epoch dates');
      check(utc(2020) === 1577836800000, 'omitted month and date use defaults');
      check(Number.isNaN(utc(2020, undefined)) && Number.isNaN(utc(2020, 0, undefined)),
        'explicit undefined converts to NaN rather than using an omitted-argument default');
      check(utc(99, 0, 1) === 915148800000 && utc(0, 0, 1) === -2208988800000, '0 through 99 year adjustment');
      check(utc(2020, 12, 1) === 1609459200000, 'month overflow');
      check(utc(2020, 0, 0) === 1577750400000, 'day underflow');
      check(utc(2020, -1, 1) === 1575158400000, 'negative month');
      check(utc(2000, 1, 29) === 951782400000 && utc(1900, 1, 29) === utc(1900, 2, 1),
        'leap year normalization');
      check(utc(1970, 0, 1, 24) === 86400000, 'time overflow');
      check(utc(1970, 0, 1, 0, 0, 0, 1.9) === 1, 'truncate each component');
      check(utc(1970, 0, 1, 80063993375, 29, 1, -288230376151711740) === 29312,
        'MakeTime uses specified multiply and left-to-right add order');
      check(utc(1970, 0, 213503982336, 0, 0, 0, -18446744073709552000) === 34447360,
        'MakeDate multiplies day before adding time');
      check(Number.isNaN(utc()) && Number.isNaN(utc(Infinity)), 'missing and out of range arguments');
      check(Number.isNaN(utc(275760, 8, 14)) && utc(275760, 8, 13) === 8640000000000000,
        'time clip boundary');
      check(utc(1000000, -12000000, 1) === -62167219200000,
        'large year and month cancellation is normalized before time clipping');
      check(utc(1000000000000000, -12000000000000000, 1) === -62167219200000,
        'exact large finite year and month cancellation');
      var trace = '', ordered = {
        valueOf: function () { trace += 'y'; return 1970; }
      };
      check(Number.isNaN(utc(ordered, {valueOf:function(){trace += 'm';return Infinity;}},
        {valueOf:function(){trace += 'd';return 1;}})), 'infinite component gives NaN');
      check(trace === 'ymd', 'all coercions happen in order even when an earlier component is infinite');
      var nanOrder = '';
      check(Number.isNaN(utc({valueOf:function(){nanOrder += 'y';return 2020;}},
        {valueOf:function(){nanOrder += 'm';return NaN;}},
        {valueOf:function(){nanOrder += 'd';return 1;}})) && nanOrder === 'ymd',
        'NaN component returns NaN after all arguments have been converted');
      nanOrder = '';
      check(Number.isNaN(utc({valueOf:function(){nanOrder += 'y';return Infinity;}},
        {valueOf:function(){nanOrder += 'm';return 0;}},
        {valueOf:function(){nanOrder += 'd';return 1;}},
        {valueOf:function(){nanOrder += 'h';return 0;}})) && nanOrder === 'ymdh',
        'infinite component returns NaN after all arguments have been converted');
      var throwing = {}, threw = false;
      try { utc(1970, 0, {valueOf:function(){throw throwing;}}, {valueOf:function(){throw new Error('later argument');}}); }
      catch (error) { threw = error === throwing; }
      check(threw, 'abrupt conversion stops later arguments');
      check(utc.call(null, 1970) === 0, 'generic static receiver');
      try { new utc(1970); throw new Error('constructible'); }
      catch (error) { check(error instanceof TypeError, 'not constructible'); }
      print('Date.UTC ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Date.UTC ok\n"
    );
}
