function check(x) { if (!x) throw new Error('web error events'); }
// Node lacks these HTML event classes and the global event target.
if (typeof ErrorEvent === 'function') {
    const e=new ErrorEvent('test',{message:'m',filename:'f',lineno:-1,colno:7,error:42,cancelable:true});
    check(e instanceof Event && e instanceof ErrorEvent);
    check(e.message==='m' && e.filename==='f' && e.lineno===4294967295 && e.colno===7 && e.error===42);
    check(!e.isTrusted && e.cancelable);
    e.initEvent('other');check(e.error===42 && e.message==='m');
    const defaults=new ErrorEvent('x');
    check(defaults.message==='' && defaults.filename==='' && defaults.lineno===0 && defaults.colno===0 && defaults.error===undefined);
    check(new ErrorEvent('x',{error:null}).error===null);
    check(new ErrorEvent('x',{filename:'\ud800'}).filename==='\ufffd');
    check(ErrorEvent.length===1&&PromiseRejectionEvent.length===2);
    let threw=false;try{ErrorEvent('x')}catch(e){threw=e instanceof TypeError}check(threw);
    threw=false;try{Object.getOwnPropertyDescriptor(ErrorEvent.prototype,'error').get.call({})}catch(e){threw=e instanceof TypeError}check(threw);
    class MyErrorEvent extends ErrorEvent {}
    check(new MyErrorEvent('x') instanceof MyErrorEvent);
    const p=Promise.resolve(42);
    const r=new PromiseRejectionEvent('reject',{promise:p,reason:undefined});
    check(r.promise===p && r.reason===undefined && r instanceof Event && !r.isTrusted);
    threw=false;try{new PromiseRejectionEvent('x',{})}catch(e){threw=e instanceof TypeError}check(threw);
    const opaque={get then(){throw Error('must not assimilate')}};
    check(new PromiseRejectionEvent('x',{promise:opaque}).promise===opaque);
    threw=false;try{new PromiseRejectionEvent('x',{promise:1})}catch(e){threw=e instanceof TypeError}check(threw);
    let converted=0;threw=false;
    try{new PromiseRejectionEvent({toString(){converted++;return 'x'}})}catch(e){threw=e instanceof TypeError}
    check(threw&&converted===0);
    const order=[];
    new ErrorEvent('x',{
      get bubbles(){order.push('b');return false},get cancelable(){order.push('c');return false},
      get colno(){order.push('col');return {valueOf(){order.push('col-value');return 0}}},
      get composed(){order.push('com');return false},get error(){order.push('e')},get filename(){order.push('f');return ''},
      get lineno(){order.push('l');return 0},get message(){order.push('m');return ''}
    });
    check(order.join()==='b,c,col,col-value,com,e,f,l,m');
    threw=false;try{reportError.call({},42)}catch(e){threw=e instanceof TypeError}check(threw);
    let calls=0;
    onerror=function(message,file,line,col,error){
        check(arguments.length===5 && message==='m' && file==='f' && line===1 && col===2 && error===3 && this===globalThis);
        calls++;return true;
    };
    check(!dispatchEvent(new ErrorEvent('error',{message:'m',filename:'f',lineno:1,colno:2,error:3,cancelable:true})));
    check(calls===1);
    onerror=()=>false;check(dispatchEvent(new ErrorEvent('error',{cancelable:true})));
    onerror=null;
    const errors=[];
    function listener(e){check(e instanceof ErrorEvent && e.cancelable && e.isTrusted && e.target===globalThis);errors.push(e.error);e.preventDefault();}
    addEventListener('error',listener);
    const thrown={example:1};reportError(thrown);check(errors[0]===thrown);
    const target=new EventTarget();target.addEventListener('x',()=>{throw 2});target.dispatchEvent(new Event('x'));
    check(errors[1]===2);
    queueMicrotask(()=>{throw 3});
    queueMicrotask(()=>{check(errors[2]===3);removeEventListener('error',listener);console.log('error reporting ok');});
    let early=Promise.reject('early');
    queueMicrotask(()=>early.catch(()=>{}));
    let late;
    const notifications=[];
    onunhandledrejection=function(e){
        check(e instanceof PromiseRejectionEvent && e.cancelable && e.isTrusted && this===globalThis);
        check(e.promise===late && e.reason==='late');notifications.push('unhandled');e.preventDefault();
        setTimeout(()=>late.catch(()=>{}),0);
    };
    onrejectionhandled=function(e){
        check(e.promise===late && e.reason==='late' && !e.cancelable && e.isTrusted);
        notifications.push('handled');check(notifications.join()==='unhandled,handled');
        onunhandledrejection=null;onrejectionhandled=null;
        console.log('rejection tracking ok');
    };
    late=Promise.reject('late');
    for (const fn of [ErrorEvent,PromiseRejectionEvent,reportError,Object.getOwnPropertyDescriptor(ErrorEvent.prototype,'message').get]) {
        check(Function.prototype.toString.call(fn).includes('[native code]'));
    }
} else {
    // The pinned Node oracle has no web rejection tracker/event interfaces.
    queueMicrotask(()=>console.log('error reporting ok'));
    setTimeout(()=>console.log('rejection tracking ok'),0);
}
console.log('error events ok');
