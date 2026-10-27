use ferroscript::{compile_javascript, execute_javascript};

#[test]
fn replace_all_literal_protocol_and_replacement_semantics() {
    let source = r#"
      var n=0; function check(x){n++;if(!x)throw new Error('replaceAll '+n);}
      check(String.prototype.replaceAll.name==='replaceAll' && String.prototype.replaceAll.length===2);
      check('a.b.a'.replaceAll('.', '$&!')==='a.!b.!a');
      check('abababa'.replaceAll('aba','[$&]')==='[aba]b[aba]');
      check('abc'.replaceAll('', '-')==='-a-b-c-');
      check('abc'.replaceAll('', function(m,p){return p;})==='0a1b2c3');
      check(''.replaceAll('', function(m,p){return '['+p+']';})==='[0]');
      check('abc'.replaceAll('z','$`-$\'')==='abc');
      check('ab'.replaceAll('a', '$$/$&/$`/$\'/$1/$01/$99/$0/$<x>')==='$/a//b/$1/$01/$99/$0/$<x>b');
      check('012340'.replaceAll('34','[$`|$&|$\']')==='012[012|34|0]0');
      check('😀x😀'.replaceAll('😀','!')==='!x!');
      check('aba'.replaceAll('a', function(m,p,s){return m+p+':'+s;})==='a0:ababa2:aba');
      var order='', receiver={toString:function(){order+='r';return 'aaa';}}, pattern={toString:function(){order+='p';return 'a';}},
          replacement={toString:function(){order+='v';return 'x';}};
      check(String.prototype.replaceAll.call(receiver,pattern,replacement)==='xxx' && order==='rpv');
      var callbackThis, strictThis;
      'aa'.replaceAll('a',function(){callbackThis=this;return 'x';});
      'aa'.replaceAll('a',function(){'use strict';strictThis=this;return 'x';});
      check(callbackThis===globalThis && strictThis===undefined);
      var savedNumberReplace=Object.getOwnPropertyDescriptor(Number.prototype,Symbol.replace),
          savedBooleanReplace=Object.getOwnPropertyDescriptor(Boolean.prototype,Symbol.replace);
      Object.defineProperty(Number.prototype,Symbol.replace,{configurable:true,get:function(){throw new Error('number primitive @@replace read');}});
      Object.defineProperty(Boolean.prototype,Symbol.replace,{configurable:true,get:function(){throw new Error('boolean primitive @@replace read');}});
      check('a1b1c'.replaceAll(1,'X')==='aXbXc');
      check('atruebtruec'.replaceAll(true,'X')==='aXbXc');
      if(savedNumberReplace===undefined) delete Number.prototype[Symbol.replace]; else Object.defineProperty(Number.prototype,Symbol.replace,savedNumberReplace);
      if(savedBooleanReplace===undefined) delete Boolean.prototype[Symbol.replace]; else Object.defineProperty(Boolean.prototype,Symbol.replace,savedBooleanReplace);
      var called=0, custom={}, marker={}; custom[Symbol.replace]=function(s,r){called++;check(this===custom && s==='abc' && r===undefined);return marker;};
      check('abc'.replaceAll(custom)===marker && called===1);
      var methodGetter=0, getterPattern={};
      Object.defineProperty(getterPattern,Symbol.replace,{get:function(){methodGetter++;return null;}});
      check('x'.replaceAll(getterPattern,'!')==='x' && methodGetter===1);
      var sequence='', orderedPattern={};
      Object.defineProperty(orderedPattern,Symbol.replace,{get:function(){sequence+='R';return undefined;}});
      Object.defineProperty(orderedPattern,Symbol.match,{get:function(){sequence+='M';return true;}});
      Object.defineProperty(orderedPattern,'flags',{configurable:true,get:function(){sequence+='F';return 'g';}});
      threw=false;
      try{String.prototype.replaceAll.call({toString:function(){sequence+='T';return 'x';}},orderedPattern,'y');}
      catch(e){threw=e instanceof TypeError;}
      check(!threw && sequence==='MFRT');
      sequence='';
      Object.defineProperty(orderedPattern,'flags',{configurable:true,get:function(){sequence+='F';return null;}});
      try{String.prototype.replaceAll.call('x',orderedPattern,'y');}catch(e){}
      check(sequence==='MF');
      var bad={}; bad[Symbol.replace]=1; var threw=false;
      try{'x'.replaceAll(bad,'!');}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{String.prototype.replaceAll.call(null,'x','y');}catch(e){threw=e instanceof TypeError;} check(threw);
      threw=false; try{new String.prototype.replaceAll();}catch(e){threw=e instanceof TypeError;} check(threw);
      var regexpLike={}; regexpLike[Symbol.match]=true; regexpLike.flags='';
      threw=false; try{'x'.replaceAll(regexpLike,'y');}catch(e){threw=e instanceof TypeError;} check(threw);
      regexpLike.flags='g';
      check('x'.replaceAll(regexpLike,'y')==='x');
      check('xundefinedxnull'.replaceAll() === 'xundefinedxnull');
      print('replaceAll ok');
    "#;
    assert_eq!(
        execute_javascript(&compile_javascript(source).unwrap().wasm).unwrap(),
        "replaceAll ok\n"
    );
}
