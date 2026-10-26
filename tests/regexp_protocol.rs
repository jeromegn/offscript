use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn string_regexp_protocol_dispatch_and_literal_fallback() {
    let source = r#"
      var checkCount=0; function check(x){checkCount++;if(!x)throw new Error('regexp protocol '+checkCount);}
      var receiver={toString:function(){throw new Error('coerced receiver');}}, seen;
      var matcher={}, searcher={}, marker={};
      matcher[Symbol.match]=function(x){seen=x;return marker;};
      searcher[Symbol.search]=function(x){seen=x;return marker;};
      check(String.prototype.match.call(receiver,matcher)===marker && seen===receiver);
      check(String.prototype.search.call(receiver,searcher)===marker && seen===receiver);
      var getCount=0, bad={};
      Object.defineProperty(bad,Symbol.match,{get:function(){getCount++;throw marker;}});
      try{'abc'.match(bad);throw new Error('expected throw');}catch(e){check(e===marker);}
      check(getCount===1);
      bad[Symbol.search]=3;
      var threw=false; try{'abc'.search(bad);}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{String.prototype.match.call(null,matcher);}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{new String.prototype.match();}catch(e){threw=e instanceof TypeError;} check(threw);
      var observed=0;
      Object.defineProperty(String.prototype,Symbol.match,{configurable:true,get:function(){observed++;throw marker;}});
      Object.defineProperty(Array.prototype,'index',{configurable:true,set:function(){throw marker;}});
      var found='a,b,c'.match(',');
      check(found[0]===',' && found.index===1 && found.input==='a,b,c' && found.groups===undefined);
      check(observed===0 && 'abc'.search('b')===1 && 'abc'.search('z')===-1);
      check('abc'.match('z')===null);
      check('abc'.search()===0);
      check('abc'.match()[0]==='');
      check('xxnullxx'.search(null)===2 && 'xxnullxx'.match(null)[0]==='null');
      check('\uD83D\uDE00a'.search('a')===2);
      var order='', text={toString:function(){order+='t';return 'ab';}},
          literal={toString:function(){order+='p';return 'b';}};
      check(String.prototype.search.call(text,literal)===1 && order==='tp');
      threw=false; try{'abc'.search('\\d');}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{'abc'.match('a.c');}catch(e){threw=e instanceof TypeError;} check(threw);
      print('regexp protocols ok');
    "#;
    assert_eq!(execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(), "regexp protocols ok\n");
}
