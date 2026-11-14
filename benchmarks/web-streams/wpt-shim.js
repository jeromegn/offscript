// Original, deliberately small non-browser WPT adapter. External test files
// remain under target/. This is not a replacement for the browser harness.
var self = globalThis;
var __wptTests = [], __wptPassed = 0, __wptFailed = 0;
function __wptFail(message) { throw new Error(message || 'assertion failed'); }
function assert_true(x,m) { if (x !== true) __wptFail(m || 'expected true, got '+x); }
function assert_false(x,m) { if (x !== false) __wptFail(m || 'expected false, got '+x); }
function assert_equals(a,b,m) { if (!Object.is(a,b)) __wptFail((m || 'equality')+': '+String(a)+' != '+String(b)); }
function assert_not_equals(a,b,m) { if (Object.is(a,b)) __wptFail(m || 'unexpected equality'); }
function assert_array_equals(a,b,m) { assert_equals(a.length,b.length,(m || '')+' length'); for(let i=0;i<a.length;i++) assert_equals(a[i],b[i],(m || '')+' ['+i+']'); }
function assert_object_equals(a,b,m) { const ak=Object.keys(a).sort(),bk=Object.keys(b).sort(); assert_array_equals(ak,bk,m); for(const k of ak) { if(a[k] !== null && b[k] !== null && typeof a[k]==='object' && typeof b[k]==='object') assert_object_equals(a[k],b[k],m); else assert_equals(a[k],b[k],m); } }
function assert_unreached(m) { __wptFail(m || 'unreached'); }
function assert_throws_js(C, fn, m) { let caught = false; try { fn(); } catch(e) { caught = true; if (!(e instanceof C)) __wptFail((m || '')+' wrong exception '+e); } if (!caught) __wptFail((m || '')+' did not throw'); }
function assert_throws_exactly(value, fn, m) { let caught = false; try { fn(); } catch(e) { caught = true; assert_equals(e,value,m); } if (!caught) __wptFail((m || '')+' did not throw'); }
function assert_throws_dom(name, fn, m) { let caught = false; try { fn(); } catch(e) { caught=true; assert_equals(e.name,name,m); } if (!caught) __wptFail((m || '')+' did not throw'); }
function promise_rejects_js(t,C,p,m) { return Promise.resolve(p).then(()=>__wptFail((m || '')+' did not reject'),e=>{ if (!(e instanceof C)) __wptFail((m || '')+' wrong rejection '+e); }); }
function promise_rejects_exactly(t,x,p,m) { return Promise.resolve(p).then(()=>__wptFail((m || '')+' did not reject'),e=>assert_equals(e,x,m)); }
function promise_rejects_dom(t,name,p,m) { return Promise.resolve(p).then(()=>__wptFail((m || '')+' did not reject'),e=>assert_equals(e.name,name,m)); }
function assert_less_than(a,b,m) { if (!(a<b)) __wptFail(m); }
function assert_greater_than(a,b,m) { if (!(a>b)) __wptFail(m); }
function assert_less_than_equal(a,b,m) { if (!(a<=b)) __wptFail(m); }
function assert_greater_than_equal(a,b,m) { if (!(a>=b)) __wptFail(m); }
function assert_approx_equals(a,b,e,m) { if (!(Math.abs(a-b)<=e)) __wptFail(m); }
function assert_in_array(a,b,m) { if (!b.includes(a)) __wptFail(m); }
function test(fn,name) { __wptTests.push({fn,name}); }
function promise_test(fn,name) { test(fn,name); }
function async_test(fn,name) {
  test(t => new Promise((resolve,reject) => { t.done=resolve; t.reject=reject; try {fn(t);}catch(e){reject(e);} }),name);
}
function setup() {}
function step_timeout(fn,ms) { return setTimeout(fn,ms); }
function format_value(v) { return String(v); }
function __wptContext() {
  return {cleanups:[], add_cleanup(fn){this.cleanups.push(fn);}, step_func(fn){const t=this;return function(...args){try{return fn.apply(this,args);}catch(e){if(t.reject)t.reject(e);else throw e;}};},
    step_func_done(fn){const t=this;return this.step_func(function(...args){fn.apply(this,args);t.done();});}, unreached_func(m){return ()=>assert_unreached(m);},
    step(fn){ return fn(); }, step_timeout(fn,ms){return step_timeout(fn,ms);}, done(){}};
}
async function __wptRun() {
  for (let i=0;i<__wptTests.length;i++) {
    const entry=__wptTests[i], t=__wptContext();
    console.log('CASE',i,entry.name);
    try { await entry.fn(t); __wptPassed++; console.log('PASS',i); }
    catch(e) { __wptFailed++; console.log('FAIL',i,e.name,e.message); }
    for(const fn of t.cleanups) { try {await fn();}catch(e){} }
  }
  console.log('RESULT',__wptPassed,__wptFailed,__wptTests.length);
}
