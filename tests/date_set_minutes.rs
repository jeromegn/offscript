use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn date_minute_setters_normalize_and_preserve_optional_fields() {
    let source = r#"
      var date = new Date('2020-01-02T03:04:05.006Z');
      print(date.setMinutes(9));
      print(date.toISOString());
      print(date.setUTCMinutes(10, 11));
      print(date.toISOString());
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "1577934545006\n2020-01-02T03:09:05.006Z\n1577934611006\n2020-01-02T03:10:11.006Z\n"
    );
}
