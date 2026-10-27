use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn annex_b_string_html_methods() {
    let source = r#"
      var n=0; function check(v){n++;if(!v)throw new Error('HTML method check '+n);}
      var names=['anchor','big','blink','bold','fixed','fontcolor','fontsize','italics','link','small','strike','sub','sup'];
      var lengths=[1,0,0,0,0,1,1,0,1,0,0,0,0], i=0;
      var results=['<a name="x">s</a>','<big>s</big>','<blink>s</blink>','<b>s</b>','<tt>s</tt>','<font color="red">s</font>','<font size="4">s</font>','<i>s</i>','<a href="url">s</a>','<small>s</small>','<strike>s</strike>','<sub>s</sub>','<sup>s</sup>'];
      while(i<names.length){var f=String.prototype[names[i]],d=Object.getOwnPropertyDescriptor(String.prototype,names[i]);
        check(f.name===names[i]&&f.length===lengths[i]&&d.value===f&&d.writable&&!d.enumerable&&d.configurable);
        check(!Object.prototype.hasOwnProperty.call(f,'prototype'));
        var arg=lengths[i]? (names[i]==='fontcolor'?'red':names[i]==='fontsize'?'4':names[i]==='link'?'url':'x'):undefined;
        check(f.call('s',arg)===results[i]); var threw=false;try{new f()}catch(e){threw=e instanceof TypeError}check(threw);
        i++;
      }
      check(String.prototype.anchor.call('a','x"y')==='<a name="x&quot;y">a</a>');
      check(String.prototype.fontcolor.call('a','x"y')==='<font color="x&quot;y">a</font>');
      check(String.prototype.fontsize.call('a','x"y')==='<font size="x&quot;y">a</font>');
      check(String.prototype.link.call('a','x"y')==='<a href="x&quot;y">a</a>');
      check(String.prototype.anchor.call('a')==='<a name="undefined">a</a>');
      check(String.prototype.fontcolor.call('a','<&>')==='<font color="<&>">a</font>');
      var dynamicBody=Array(33).join('x');
      check(String.prototype.bold.call(dynamicBody)==='<b>'+dynamicBody+'</b>');
      var dynamicAttribute=['green','forest'].join(' ');
      check(String.prototype.link.call('body',dynamicAttribute)==='<a href="green forest">body</a>');
      var dynamicQuotedAttribute=['x"','y'].join('');
      check(String.prototype.link.call('body',dynamicQuotedAttribute)==='<a href="x&quot;y">body</a>');
      var order='';
      var receiver={toString:function(){order+='r';return 'body'}};
      var attribute={toString:function(){order+='a';return 'value'}};
      check(String.prototype.link.call(receiver,attribute)==='<a href="value">body</a>'&&order==='ra');
      order='';
      var badReceiver={toString:function(){order+='r';return 'body'}};
      var badAttribute={toString:function(){order+='a';throw new Error('attribute')}};
      try{String.prototype.link.call(badReceiver,badAttribute)}catch(e){}
      check(order==='ra');
      order='';
      try{String.prototype.link.call(null,badAttribute)}catch(e){}
      check(order==='');
      var primitiveError=false;try{String.prototype.bold.call(null)}catch(e){primitiveError=e instanceof TypeError}check(primitiveError);
      check(String.prototype.bold.call('\ud800')==='<b>\ud800</b>');
      var symThrow=false;try{String.prototype.link.call('a',Symbol())}catch(e){symThrow=e instanceof TypeError}check(symThrow);
    "#;
    for optimize_lookups in [true, false] {
        let options = JavascriptOptions { optimize_lookups, ..Default::default() };
        let artifact = compile_javascript_with_options(&source, options).unwrap();
        assert_eq!(execute_javascript(&artifact.wasm).unwrap(), "");
    }
}
