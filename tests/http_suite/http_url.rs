use offscript::http::{self, EngineKind, ServerConfig};

fn engines() -> Vec<EngineKind> {
    vec![
        EngineKind::Wasm,
        #[cfg(feature = "http-quickjs")]
        EngineKind::QuickJs,
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bulk_path_and_query_match_native_oracle() {
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-url-collections.expected.json")).unwrap();
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: format!(
                "{}\nserve(function () {{ return Response.json(exerciseURLCollections()); }});",
                include_str!("../fixtures/http-url-collections.js")
            ),
            ..Default::default()
        })
        .await
        .unwrap();
        let body = reqwest::get(format!("http://{}/", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let actual: serde_json::Value = serde_json::from_str(&body).expect(&body);
        let metrics = server.shutdown().await.unwrap();
        let actual = actual.as_array().unwrap();
        let expected = expected.as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "{engine:?}");
        for (index, (a, e)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(a, e, "{engine:?} case {index}");
        }
        if matches!(engine, EngineKind::Wasm) {
            assert_eq!(metrics["application_host_calls"], 0);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bulk_host_port_and_authority_match_native_oracle() {
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-url-host.expected.json")).unwrap();
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: format!(
                "{}\nserve(function () {{ return Response.json(exerciseURLHost()); }});",
                include_str!("../fixtures/http-url-host.js")
            ),
            ..Default::default()
        })
        .await
        .unwrap();
        let body = reqwest::get(format!("http://{}/", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let actual: serde_json::Value = serde_json::from_str(&body).expect(&body);
        let metrics = server.shutdown().await.unwrap();
        let actual = actual.as_array().unwrap();
        let expected = expected.as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "{engine:?}");
        for (index, (a, e)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(a, e, "{engine:?} case {index}");
        }
        if matches!(engine, EngineKind::Wasm) {
            // Each URL the fixture rejects throws a TypeError, and creating
            // an error captures its stack through the host (docs/error-stack.md).
            assert_eq!(metrics["application_host_calls"], 69, "{metrics}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn url_primitives_lazy_queries_and_live_mutation_match_native_oracle() {
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: format!(
                "{}\nserve(function () {{
                    var u = new URL('http://example.test/'); u.pathname = '^';
                    if (u.pathname !== '/%5E') throw new Error('path percent-encode set');
                    var p = u.searchParams;
                    p.toString = function () {{ throw new Error('public override'); }};
                    p.append('a', 'two words');
                    if (u.search !== '?a=two+words') throw new Error('internal query serialization');
                    return Response.json(exerciseURLAllocationPaths());
                }});",
                include_str!("../fixtures/http-url-allocation-paths.js")
            ),
            ..Default::default()
        })
        .await
        .unwrap();
        let text = reqwest::get(format!("http://{}/", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        server.shutdown().await.unwrap();
        let actual: serde_json::Value = serde_json::from_str(&text).expect(&text);
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../fixtures/http-url-allocation-paths.expected.json"
        ))
        .unwrap();
        let actual = actual.as_array().unwrap();
        let expected = expected.as_array().unwrap();
        assert_eq!(actual.len(), expected.len(), "{engine:?}");
        for (index, (actual, expected)) in actual.iter().zip(expected).enumerate() {
            assert_eq!(actual, expected, "{engine:?} case {index}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_url_wpt_constructor_fixtures() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-url-wpt.json")).unwrap();
    for engine in engines() {
        let server = http::start(ServerConfig { engine, source: r#"
          serve(async function (request) {
            var cases = await request.json(), out = [];
            for (var i = 0; i < cases.length; i++) {
              var c = cases[i];
              try {
                var u = c.base === null ? new URL(c.input) : new URL(c.input, c.base);
                out.push({href:u.href, origin:u.origin, protocol:u.protocol, username:u.username, password:u.password,
                  host:u.host, hostname:u.hostname, port:u.port, pathname:u.pathname, search:u.search, hash:u.hash});
              } catch (e) { out.push({error:e.message}); }
            }
            return Response.json(out);
          });
        "#.into(), ..Default::default() }).await.unwrap();
        let response = reqwest::Client::new()
            .post(format!("http://{}/", server.address))
            .body(serde_json::to_vec(&cases).unwrap())
            .send()
            .await
            .unwrap();
        let body = response.text().await.unwrap();
        let actual: serde_json::Value = serde_json::from_str(&body).expect(&body);
        server.shutdown().await.unwrap();
        let mut errors = Vec::new();
        assert_eq!(
            actual.as_array().unwrap().len(),
            cases.as_array().unwrap().len()
        );
        for (case, actual) in cases
            .as_array()
            .unwrap()
            .iter()
            .zip(actual.as_array().unwrap())
        {
            if case.get("offscriptUnsupported").is_some() {
                assert!(
                    actual.get("error").is_some(),
                    "unsupported IDNA accepted: {case}"
                );
                continue;
            }
            let expected: serde_json::Map<String, serde_json::Value> = [
                "href", "origin", "protocol", "username", "password", "host", "hostname", "port",
                "pathname", "search", "hash",
            ]
            .into_iter()
            .filter_map(|key| case.get(key).map(|v| (key.into(), v.clone())))
            .collect();
            if actual.get("error").is_some()
                || expected.iter().any(|(k, v)| actual.get(k) != Some(v))
            {
                errors.push(serde_json::json!({"input":case["input"],"base":case["base"],"expected":expected,"actual":actual}));
            }
        }
        assert!(
            errors.is_empty(),
            "{engine:?}: {}",
            serde_json::to_string_pretty(&errors).unwrap()
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn query_mutation_iterators_encoding_and_url_setters() {
    let source = include_str!("../fixtures/http-url-operations.js");
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: format!(
                "{source}\nserve(function () {{ return Response.json(exerciseURL()); }});"
            ),
            ..Default::default()
        })
        .await
        .unwrap();
        let body = reqwest::get(format!("http://{}/", server.address))
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let actual: serde_json::Value = serde_json::from_str(&body).expect(&body);
        let expected: serde_json::Value =
            serde_json::from_str(include_str!("../fixtures/http-url-operations.expected.json"))
                .unwrap();
        let metrics = server.shutdown().await.unwrap();
        assert_eq!(actual, expected, "{engine:?}");
        if matches!(engine, EngineKind::Wasm) {
            // Each URL the fixture rejects throws a TypeError, and creating
            // an error captures its stack through the host (docs/error-stack.md).
            assert_eq!(metrics["application_host_calls"], 7, "{metrics}");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn http_url_wpt_setter_fixtures() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-url-setters-wpt.json")).unwrap();
    for engine in engines() {
        let server = http::start(ServerConfig {
            engine,
            source: r#"
          serve(async function(request){
            var cases=await request.json(),out=[];
            for(var i=0;i<cases.length;i++){
              var c=cases[i],u=new URL(c.href),result={};u[c.attribute]=c.new_value;
              var keys=Object.keys(c.expected);
              for(var j=0;j<keys.length;j++)result[keys[j]]=u[keys[j]];
              out.push(result);
            }
            return Response.json(out);
          });
        "#
            .into(),
            ..Default::default()
        })
        .await
        .unwrap();
        let body = reqwest::Client::new()
            .post(format!("http://{}/", server.address))
            .body(serde_json::to_vec(&cases).unwrap())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let actual: serde_json::Value = serde_json::from_str(&body).expect(&body);
        server.shutdown().await.unwrap();
        assert_eq!(
            actual.as_array().unwrap().len(),
            cases.as_array().unwrap().len()
        );
        for (c, a) in cases
            .as_array()
            .unwrap()
            .iter()
            .zip(actual.as_array().unwrap())
        {
            if c.get("offscriptUnsupported").is_some() {
                assert_eq!(a["href"], c["href"], "IDNA setter must leave URL unchanged");
            } else {
                assert_eq!(*a, c["expected"], "{engine:?}: {c}");
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn malformed_http_urls_are_rejected() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/http-url-invalid-wpt.json")).unwrap();
    for engine in engines() {
        let server=http::start(ServerConfig{engine,source:r#"
          serve(async function(request){var cases=await request.json(),bad=[];
            for(var i=0;i<cases.length;i++){var c=cases[i];try{var u=c.base===null?new URL(c.input):new URL(c.input,c.base);bad.push([c.input,c.base,u.href]);}catch(e){}}
            return Response.json(bad);
          });
        "#.into(),..Default::default()}).await.unwrap();
        let body = reqwest::Client::new()
            .post(format!("http://{}/", server.address))
            .body(serde_json::to_vec(&cases).unwrap())
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        server.shutdown().await.unwrap();
        assert_eq!(body, "[]", "{engine:?}");
    }
}
