use ferroscript::{compile_javascript_with_options, execute_javascript, JavascriptOptions};

#[test]
fn iterator_done_uses_javascript_truthiness() {
    let source = r#"
function check(ok){if(!ok) throw new Error('iterator done truthiness');}
var vals=[undefined,null,false,0,-0,NaN,'',0n,true,1,-1,0.5,-0.5,'0','x',1n,Symbol('x'),{}];
var want=[1,1,1,1,1,1,1,1,0,0,0,0,0,0,0,0,0,0];
for(var index=0;index<vals.length;index++){
  var steps=0, it={next:function(){if(steps++===0)return {value:9,done:vals[index]};return {done:true};}};
  var source={};source[Symbol.iterator]=function(){return it;};var count=0;
  for(var value of source){count++;}
  check(count===want[index]);
}
print('iterator done truthiness ok');
    "#;
    for optimize_bindings in [false, true] {
        let options = JavascriptOptions {
            optimize_bindings,
            ..Default::default()
        };
        let artifact = compile_javascript_with_options(source, options).unwrap();
        assert_eq!(
            execute_javascript(&artifact.wasm).unwrap(),
            "iterator done truthiness ok\n",
            "optimize_bindings={optimize_bindings}"
        );
    }
}
