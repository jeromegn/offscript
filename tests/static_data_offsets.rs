use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn empty_static_data_does_not_alias_ordinary_property_names() {
    let source = r#"
      var empty = '';
      if (empty !== '') throw new Error('empty string changed');
      if (Object.keys({a:1,b:2}).join(',') !== 'a,b') throw new Error('ordinary keys');
      if (Object.keys({1:'one',a:'A',0:'zero'}).sort().join(',') !== '0,1,a') throw new Error('numeric keys');
      var emptyFirst = {'':1,a:2};
      if (Object.keys(emptyFirst).join(',') !== ',a' || emptyFirst[''] !== 1 || emptyFirst.a !== 2) throw new Error('empty key before a');
      var aFirst = {a:2,'':1};
      if (Object.keys(aFirst).join(',') !== 'a,' || aFirst.a !== 2 || aFirst[''] !== 1) throw new Error('a before empty key');

      // Annex B's static tag name "a" follows an empty static name in the
      // generated Wasm data table. Exercise it when that feature is present.
      if (typeof String.prototype.anchor === 'function') {
        if ('text'.anchor('name') !== '<a name="name">text</a>') throw new Error('anchor output');
        if (Object.keys({a:1,b:2}).join(',') !== 'a,b') throw new Error('keys after anchor');
      }
      print('static data offsets ok');
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "static data offsets ok\n"
    );
}
