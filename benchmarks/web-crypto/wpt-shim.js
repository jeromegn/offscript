// Original browser-free harness subset. Downloaded WPT source stays in target/.
let passes=0,failures=0;const jobs=[];
globalThis.self=globalThis;
class AssertionError extends Error {}
function fail(s){throw new AssertionError(s)}
function assert_true(v,m){if(v!==true)fail(m||'expected true')}
function assert_false(v,m){if(v!==false)fail(m||'expected false')}
function assert_equals(a,b,m){if(!Object.is(a,b))fail((m||'equals')+': '+a+' != '+b)}
function assert_not_equals(a,b,m){if(Object.is(a,b))fail(m||'not equals')}
function assert_unreached(m){fail(m||'unreached')}
function assert_array_equals(a,b,m){assert_equals(a.length,b.length,m);for(let i=0;i<a.length;i++)assert_equals(a[i],b[i],m)}
function assert_throws_dom(name,f,m){let e;try{f()}catch(x){e=x}assert_true(e!==undefined,m);assert_equals(e.name,name,m)}
function assert_throws_js(C,f,m){let e;try{f()}catch(x){e=x}assert_true(e instanceof C,m)}
function assert_throws_quotaexceedederror(f){assert_throws_dom('QuotaExceededError',f)}
function test(f,name){try{f();passes++}catch(e){failures++;console.log('FAIL',name,e.name,e.message)}}
function promise_rejects_dom(t,name,p){return p.then(()=>fail('expected rejection '+name),e=>assert_equals(e.name,name))}
function promise_rejects_js(t,C,p){return p.then(()=>fail('expected rejection'),e=>assert_true(e instanceof C))}
function promise_test(f,name){jobs.push([f,name])}
let explicitDone=false, completed=false;
function setup(o){if(o&&o.explicit_done)explicitDone=true}
async function finish(){let at=0;while(at<jobs.length||(explicitDone&&!completed)){if(at>=jobs.length){await Promise.resolve();continue}const [f,n]=jobs[at++];try{await f({step_func:f=>f,unreached_func:()=>()=>fail('unreached'),add_cleanup:()=>{}});passes++}catch(e){failures++;console.log('FAIL',n,e.name,e.message)}}console.log('RESULT',passes,failures)}
function done(){completed=true}
function assert_own_property(o,k,m){assert_true(Object.prototype.hasOwnProperty.call(o,k),m)}
function assert_class_string(o,s,m){assert_equals(Object.prototype.toString.call(o),'[object '+s+']',m)}
function assert_implements(v,m){assert_true(!!v,m)}
function assert_greater_than(a,b,m){assert_true(a>b,m)}
function assert_less_than(a,b,m){assert_true(a<b,m)}
function assert_less_than_equal(a,b,m){assert_true(a<=b,m)}
function assert_greater_than_equal(a,b,m){assert_true(a>=b,m)}
function assert_object_equals(a,b,m){assert_equals(JSON.stringify(a),JSON.stringify(b),m)}
function subsetTest(f,...args){return f(...args)}
function subsetTestByKey(key,f,...args){return f(...args)}
