use ferroscript::{
    JavascriptOptions, compile_javascript, compile_javascript_with_options, execute_javascript,
};

#[test]
fn dense_array_keys_reflect_holes_descriptors_integrity_and_prototypes() {
    let source = r#"
      var a=[];a[2]='c';a[0]=undefined;a.foo=1;a['01']=2;a[1]='b';
      print(Object.keys(a).join(','));
      print(Object.getOwnPropertyNames(a).join(','));
      var seen='';for(var k in a)seen+=k+',';print(seen);

      delete a[1];
      print(Object.keys(a).join(','));
      var snapshot=Object.keys(a);delete a[2];
      print(snapshot.join(','));print(Object.keys(a).join(','));

      var d=['x','y','z'];
      Object.defineProperty(d,'1',{enumerable:false});
      print(Object.keys(d).join(','));print(Object.getOwnPropertyNames(d).join(','));
      Object.defineProperty(d,'1',{enumerable:true});
      Object.seal(d);print(Object.keys(d).join(','));
      Object.freeze(d);print(Object.keys(d).join(','));

      var arrayProto=Object.create(Array.prototype);
      arrayProto[0]='inherited-zero';arrayProto[1]='inherited-one';arrayProto.extra='extra';
      var inheritedArray=['own-zero'];Object.setPrototypeOf(inheritedArray,arrayProto);
      var arrayKeys='';for(var q in inheritedArray)arrayKeys+=q+',';
      print(arrayKeys);
      Object.defineProperty(inheritedArray,'0',{enumerable:false});
      arrayKeys='';for(var q in inheritedArray)arrayKeys+=q+',';
      print(arrayKeys);

      var frozenProto=Object.create(Array.prototype);frozenProto.inherited='prototype';
      var frozenArray=['left','right'];Object.setPrototypeOf(frozenArray,frozenProto);Object.freeze(frozenArray);
      var frozenKeys='';for(var q in frozenArray)frozenKeys+=q+',';print(frozenKeys);
      delete inheritedArray[0];
      arrayKeys='';for(var q in inheritedArray)arrayKeys+=q+',';
      print(arrayKeys);

      var proto={};proto[0]='inherited-index';proto.shared='inherited';proto.tail='tail';
      var child=Object.create(proto);child[0]='own-index';child.first=1;
      Object.defineProperty(child,'shared',{value:2,enumerable:false});
      var inherited='';for(var p in child)inherited+=p+',';print(inherited);

      var boundary=[];boundary['4294967294']='last-index';boundary['2147483648']='wide-index';boundary.named=1;
      print(Object.keys(boundary).join(','));print(Object.getOwnPropertyNames(boundary).join(','));
    "#;
    let artifact = compile_javascript(source).unwrap();
    assert_eq!(
        execute_javascript(&artifact.wasm).unwrap(),
        "0,1,2,foo,01\n0,1,2,length,foo,01\n0,1,2,foo,01,\n0,2,foo,01\n0,2,foo,01\n0,foo,01\n0,2\n0,1,2,length\n0,1,2\n0,1,2\n0,1,extra,\n1,extra,\n0,1,inherited,\n0,1,extra,\n0,first,tail,\n2147483648,4294967294,named\n2147483648,4294967294,length,named\n"
    );
}
#[test]
fn ordinary_object_keys_order_indices_before_insertion_ordered_names() {
    let source = r#"
      var compact={'2':'two','10':'ten','01':'leading','b':'bee','1':'one','a':'aye'};
      print(Object.keys(compact).join(','));
      var dynamic={};dynamic.z=1;dynamic['4294967295']=2;dynamic['4294967294']=3;
      dynamic['2147483648']=8;dynamic['10']=4;dynamic['2']=5;dynamic['0']=9;dynamic['01']=6;dynamic.a=7;
      print(Object.keys(dynamic).join(','));
      delete dynamic['10'];dynamic['10']=8;delete dynamic.z;dynamic.z=10;
      print(Object.keys(dynamic).join(','));
      Object.defineProperty(dynamic,'2',{enumerable:false});
      print(Object.keys(dynamic).join(','));
      var seen='';for(var k in dynamic)seen+=k+',';print(seen);
    "#;
    let expected = "1,2,10,01,b,a\n0,2,10,2147483648,4294967294,z,4294967295,01,a\n0,2,10,2147483648,4294967294,4294967295,01,a,z\n0,10,2147483648,4294967294,4294967295,01,a,z\n0,10,2147483648,4294967294,4294967295,01,a,z,\n";
    for optimize_bindings in [false, true] {
        for optimize_lookups in [false, true] {
            let artifact = compile_javascript_with_options(
                source,
                JavascriptOptions {
                    optimize_bindings,
                    optimize_lookups,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(
                execute_javascript(&artifact.wasm).unwrap(),
                expected,
                "bindings={optimize_bindings}, lookups={optimize_lookups}"
            );
        }
    }
}

#[test]
fn ordinary_object_key_order_allocates_scratch_only_when_reordering() {
    for (object, expected) in [
        ("{a:1,b:2}", "0\na,b\n"),
        ("{0:1,1:2,a:3}", "0\n0,1,a\n"),
        ("{a:1,2:2,0:3}", "2\n0,2,a\n"),
    ] {
        let source = format!("print(Object.keys({object}).join(','));");
        let artifact = compile_javascript(&source).unwrap();
        let mut wat = String::new();
        let mut in_order = false;
        let mut inserted_global = false;
        let mut found_order = false;
        for line in artifact.wat.lines() {
            let text = line.trim();
            if !inserted_global && text.starts_with("(global $") {
                wat.push_str("(global $test_order_arrays (mut i32) (i32.const 0))\n");
                inserted_global = true;
            }
            if text.starts_with("(func $") {
                in_order = text.starts_with("(func $fs_order_ordinary_property_names");
                found_order |= in_order;
            }
            if in_order && (text == "array.new $I64Array" || text == "array.new $StringArray") {
                wat.push_str("global.get $test_order_arrays\ni32.const 1\ni32.add\nglobal.set $test_order_arrays\n");
            }
            if in_order && text == "return" {
                wat.push_str("global.get $test_order_arrays\nf64.convert_i32_u\ncall $new_number\ncall $create_arguments_1\ncall $log\n");
            }
            wat.push_str(line);
            wat.push('\n');
        }
        assert!(inserted_global && found_order);
        let instrumented = wat::parse_str(wat).unwrap();
        let output = execute_javascript(&instrumented).unwrap();
        let bootstrap = output.strip_suffix(expected).unwrap_or_else(|| panic!("{object}: {output:?}, expected suffix {expected:?}"));
        // Runtime setup may enumerate additional ordinary objects. Their
        // zero readings must leave the measured allocation budget unchanged.
        assert!(bootstrap.lines().all(|line| line == "0"), "{object}: {output:?}");
    }
}
