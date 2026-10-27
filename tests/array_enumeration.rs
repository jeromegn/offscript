use ferroscript::{compile_javascript, execute_javascript};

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
