#![cfg(feature = "http")]
use ferroscript::http::{self, EngineKind, ServerConfig};
use std::time::Duration;

fn engines() -> Vec<EngineKind> {
    vec![
        EngineKind::Wasm,
        #[cfg(feature = "http-quickjs")]
        EngineKind::QuickJs,
    ]
}
async fn get(server: &http::Server, path: &str) -> String {
    reqwest::get(format!("http://{}{path}", server.address))
        .await
        .unwrap()
        .text()
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timers_order_cancel_arguments_startup_and_lifecycle() {
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
          var startup=false, afterResponse=0, cancelled=0;
          setTimeout(function(){startup=true;},0);
          serve(async function(r){
            if(r.url.indexOf('/check')>=0)return Response.json([startup,afterResponse,cancelled,__fsTimerCount]);
            var trace=[];
            var bad=setTimeout(function(){cancelled++;},0);clearTimeout(bad);clearTimeout(bad);clearTimeout(999999);
            var p=new Promise(function(resolve){setTimeout(function(a,b){trace.push(a+b);resolve();},0,'a','b');});
            Promise.resolve().then(function(){trace.push('micro');});trace.push('sync');
            await p;
            setTimeout(function(){afterResponse++;},20);
            return Response.json(trace);
          });
        "#.into(),..Default::default()}).await.unwrap();
        assert_eq!(
            get(&server, "/").await,
            r#"["sync","micro","ab"]"#,
            "{engine:?}"
        );
        tokio::time::sleep(Duration::from_millis(70)).await;
        assert_eq!(get(&server, "/check").await, "[true,1,0,0]", "{engine:?}");
        let metrics = server.shutdown().await.unwrap();
        assert_eq!(metrics["active_timers"], 0);
        assert_eq!(metrics["timers_fired"], 3);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn abort_deadlines_composition_reason_and_cleanup() {
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
          serve(async function(){
            var controller=new AbortController(), timeout=AbortSignal.timeout(10), signal=AbortSignal.any([controller.signal,timeout]);
            var count=0;function listener(e){if(e.target!==signal||this!==signal)throw new Error('event');count++;}
            signal.addEventListener('abort',listener,{once:true});signal.addEventListener('abort',listener);
            var pending=new Promise(function(resolve){signal.addEventListener('abort',resolve);});
            await pending;
            var reason='';try{signal.throwIfAborted();}catch(e){reason=e.name;}
            var other=AbortSignal.any([AbortSignal.abort('first'),AbortSignal.abort('second')]);
            var invalid=0;try{AbortSignal.timeout(-1);}catch(e){invalid++;}try{AbortSignal.timeout(Infinity);}catch(e){invalid++;}try{AbortSignal.any([{}]);}catch(e){invalid++;}try{setTimeout('bad',0);}catch(e){invalid++;}
            controller.abort('late');
            return Response.json([signal.aborted,reason,count,other.reason,invalid,controller.signal._algorithms.length,__fsTimerCount]);
          });
        "#.into(),..Default::default()}).await.unwrap();
        assert_eq!(
            get(&server, "/").await,
            r#"[true,"TimeoutError",1,"first",4,0,0]"#,
            "{engine:?}"
        );
        assert_eq!(server.shutdown().await.unwrap()["active_timers"], 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timer_resumptions_preserve_request_owner_and_deadlines_abort_fetch() {
    let upstream = http::start(ServerConfig {
        engine: EngineKind::Native,
        ..Default::default()
    })
    .await
    .unwrap();
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:format!(r#"
          var url='http://{}/fixed';
          serve(async function(request){{
            if(request.url.indexOf('/timeout')>=0){{
              try{{await fetch(request.headers.get('x-upstream'),{{signal:AbortSignal.any([request.signal,AbortSignal.timeout(20)])}});return new Response('unexpected');}}
              catch(e){{return new Response(e.name);}}
            }}
            await new Promise(function(resolve){{setTimeout(resolve,10);}});
            var response=await fetch(url);return new Response(await response.text());
          }});
        "#,upstream.address),..Default::default()}).await.unwrap();
        let mut tasks = tokio::task::JoinSet::new();
        for _ in 0..12 {
            let url = format!("http://{}/", server.address);
            tasks.spawn(async move { reqwest::get(url).await.unwrap().text().await.unwrap() });
        }
        while let Some(result) = tasks.join_next().await {
            assert_eq!(result.unwrap(), "Hello, world!");
        }
        let slow = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = slow.local_addr().unwrap();
        let held = tokio::spawn(async move {
            let (_socket, _) = slow.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(2)).await;
        });
        let response = reqwest::Client::new()
            .get(format!("http://{}/timeout", server.address))
            .header("x-upstream", format!("http://{address}/"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.text().await.unwrap(), "TimeoutError");
        held.abort();
        tokio::time::sleep(Duration::from_millis(30)).await;
        let m = server.shutdown().await.unwrap();
        assert_eq!(m["active_timers"], 0);
        assert_eq!(m["active_io_tasks"], 0);
        assert_eq!(m["active_fetches"], 0);
    }
    upstream.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_cancels_long_timers_and_timer_exceptions_do_not_stop_worker() {
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
          setTimeout(function(){throw new Error('late');},1000000);
          serve(function(r){
            if(r.url.indexOf('/ok')>=0)return new Response('ok');
            return new Promise(function(){setTimeout(function(){throw new Error('timer failed');},0);});
          });
        "#.into(),..Default::default()}).await.unwrap();
        assert!(get(&server, "/").await.contains("timer failed"));
        assert_eq!(get(&server, "/ok").await, "ok");
        assert_eq!(server.metrics()["active_timers"], 1);
        let metrics = tokio::time::timeout(Duration::from_secs(2), server.shutdown())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(metrics["active_timers"], 0);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn timer_fifo_nesting_and_composite_abort_event_order() {
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
          serve(async function(){
            var order=[], pending=[];
            for(var i=0;i<80;i++)(function(i){pending.push(new Promise(function(resolve){setTimeout(function(){order.push(i);resolve();},0);}));})(i);
            await Promise.all(pending);
            for(var j=0;j<order.length;j++)if(order[j]!==j)throw new Error('Timer FIFO');
            var nested=0,min=99;
            await new Promise(function(resolve){function step(){var previous=__fsTimerNesting;var id=setTimeout(function(){nested++;if(nested<10)step();else resolve();},0);if(previous>5)min=Math.min(min,__fsTimers[id].delay);}step();});
            var controller=new AbortController(),a=AbortSignal.any([controller.signal]),b=AbortSignal.any([a]),events=[];
            controller.signal.addEventListener('abort',function(){events.push('source:'+a.aborted+':'+b.aborted);});
            a.addEventListener('abort',function(){events.push('a');});b.addEventListener('abort',function(){events.push('b');});
            controller.abort('reason');
            return Response.json([order.length,nested,min,events,a.reason,b.reason,controller.signal._algorithms.length,__fsTimerCount]);
          });
        "#.into(),..Default::default()}).await.unwrap();
        assert_eq!(
            get(&server, "/").await,
            r#"[80,10,4,["source:true:true","a","b"],"reason","reason",0,0]"#,
            "{engine:?}"
        );
        assert_eq!(server.shutdown().await.unwrap()["active_timers"], 0);
    }
}
