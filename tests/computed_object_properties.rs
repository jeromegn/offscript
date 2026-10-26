use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn computed_keys_define_own_string_and_symbol_properties_in_order() {
    let source = r#"
      function check(v){if(!v)throw new Error('computed object property');}
      var sym=Symbol('value'), accessor=Symbol('accessor'), method=Symbol('method');
      var order='', seen=0, assigned=0;
      var key={}; key[Symbol.toPrimitive]=function(hint){check(hint==='string');order+='k';return sym;};
      function makeValue(){order+='v';return 12;}
      Object.defineProperty(Object.prototype,'watched',{configurable:true,set:function(){assigned++;}});
      Object.defineProperty(Object.prototype,'plain',{configurable:true,set:function(){assigned++;}});
      var plain=7;
      var object={
        [key]:makeValue(),
        watched:4,
        plain,
        get [accessor](){return seen;},
        set [accessor](v){seen=v;},
        [method](x){return this[sym]+x;},
        ['__proto__']:99
      };
      check(order==='kv' && object[sym]===12 && object.watched===4 && object.plain===7 && assigned===0);
      check(object.hasOwnProperty(sym) && object.hasOwnProperty('watched') && object.hasOwnProperty('__proto__'));
      check(object.__proto__===99 && object[method](5)===17);
      object[accessor]=8; check(object[accessor]===8);
      var d=Object.getOwnPropertyDescriptor(object,accessor);
      check(typeof d.get==='function' && typeof d.set==='function' && d.enumerable && d.configurable);
      check(object[method].name==='[method]' && d.get.name==='get [accessor]' && d.set.name==='set [accessor]');
      delete Object.prototype.watched; delete Object.prototype.plain;
      print('computed object properties ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "computed object properties ok\n");
}

#[test]
fn later_literal_data_replaces_an_accessor_without_calling_it() {
    let source = r#"
      var key=Symbol(), writes=0;
      var object={set [key](v){writes++;}, [key]:3};
      if(writes!==0 || object[key]!==3) throw new Error('accessor replacement');
      var d=Object.getOwnPropertyDescriptor(object,key);
      if(!d.writable || !d.enumerable || !d.configurable) throw new Error('literal flags');
      print('accessor replacement ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "accessor replacement ok\n");
}
