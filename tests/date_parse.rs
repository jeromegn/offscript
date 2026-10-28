use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_parse_iso_format_and_ordered_string_conversion() {
    let source = r#"
      function check(value, message) { if (!value) throw new Error('Date.parse: ' + message); }
      var parse = Date.parse;
      check(parse.name === 'parse' && parse.length === 1, 'builtin metadata');
      var dateDescriptor = Object.getOwnPropertyDescriptor(Date, 'parse');
      check(dateDescriptor.writable && !dateDescriptor.enumerable && dateDescriptor.configurable,
        'static descriptor');
      try { new parse('1970'); throw new Error('constructible'); }
      catch (error) { check(error instanceof TypeError, 'not constructible'); }
      check(parse('1970') === 0 && parse('1970-01') === 0 && parse('1970-01-01') === 0,
        'date-only forms default to UTC midnight');
      check(parse('1970-01-01T00:00Z') === 0 && parse('1970-01-01T00:00:00.000Z') === 0,
        'UTC date-time forms');
      check(parse('1970T00:00Z') === 0 && parse('1970-01T00:00Z') === 0,
        'year-only and year-month forms may be followed by a time');
      check(parse('1970-01-01T01:00:00+01:00') === 0 &&
        parse('1970-01-01T00:00:00-01:00') === 3600000, 'numeric timezone offsets');
      check(parse('1970-01-01T24:00Z') === 86400000, '24:00 boundary');
      check(parse('2000-02-29T12:34:56.7Z') === 951827696700 &&
        parse('1900-02-29') === parse('1900-03-01') &&
        parse('0000-01-01') === -62167219200000, 'leap dates, fractions and year zero');
      check(parse('2020-02-30T00:00:00.000Z') === 1583020800000 &&
        parse('2000-04-31') === 957139200000, 'day values 01 through 31 normalize across month boundaries');
      check(parse('-000001-01-01') === -62198755200000 &&
        parse('+000000-01-01') === -62167219200000 &&
        parse('+000001-01-01T00:00:00.000Z') === -62135596800000 &&
        parse('+010000-01-01') === 253402300800000, 'expanded years');
      var invalid = [
        '', ' 1970-01-01', '1970-01-01 ', '1970-00-01', '1970-13-01', '1970-02-32',
        '2020-02-32T00:00:00.000Z', '2000-04-32', '1970-1-01', '1970-01-1',
        '1970-01-01t00:00Z',
        '1970-01-01T24:01Z', '1970-01-01T23:60Z', '1970-01-01T23:59:60Z',
        '1970-01-01T00:00:00.1234Z', '1970-01-01T00:00:00.Z',
        '1970-01-01T00:00:00+24:00', '1970-01-01T00:00:00+01:60',
        '-000000-01-01', '+275761', '+275761-01-01'
      ], index = 0;
      while (index < invalid.length) {
        check(Number.isNaN(parse(invalid[index])), 'rejects ' + invalid[index]);
        index++;
      }
      check(Number.isNaN(parse()) && Number.isNaN(parse(undefined)), 'undefined converts to a non-date string');
      var order = '';
      var input = { [Symbol.toPrimitive]: function (hint) { order += hint; return '1970-01-01'; } };
      check(parse(input) === 0 && order === 'string', 'uses ToString with string hint');
      var thrown = {}, caught = false;
      try { parse({ [Symbol.toPrimitive]: function () { throw thrown; } }); }
      catch (error) { caught = error === thrown; }
      check(caught, 'propagates ToString abrupt completion');
      caught = false; try { parse(Symbol('date')); } catch (error) { caught = error instanceof TypeError; }
      check(caught, 'ToString rejects a Symbol');
      caught = false; try { parse(Object(Symbol('date'))); } catch (error) { caught = error instanceof TypeError; }
      check(caught, 'ToString rejects a boxed Symbol');
      caught = false;
      try { parse({ [Symbol.toPrimitive]: function () { return Symbol('date'); } }); }
      catch (error) { caught = error instanceof TypeError; }
      check(caught, 'ToString rejects an object that converts to a Symbol');
      var originalString = String, originalCodeAt = String.prototype.charCodeAt, poisonedResult;
      try {
        String = function () { throw new Error('mutable String was consulted'); };
        originalString.prototype.charCodeAt = function () { throw new Error('mutable charCodeAt was consulted'); };
        poisonedResult = parse('1970-01-01');
      } finally {
        String = originalString;
        originalString.prototype.charCodeAt = originalCodeAt;
      }
      check(poisonedResult === 0, 'uses captured string conversion and code-unit access');
      print('Date.parse ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "Date.parse ok\n"
    );
}
