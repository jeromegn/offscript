# Examples

Run these commands from the repository root. The script and servers need
only the [Offscript CLI](https://offscript.run/docs/install/) unless noted.

## Run a TypeScript script

[receipt.ts](receipt.ts) totals an order in cents and prints a receipt for `$9.75`.

```sh
offscript examples/receipt.ts
```

## Serve HTTP

Start with [hello.ts](http/hello.ts). In another terminal, run
`curl 'http://127.0.0.1:8000/?name=Ada'` to see `Hello, Ada!`.

```sh
offscript serve examples/http/hello.ts
```

Stop the server with Ctrl+C before trying another example on port 8000.

| Try | Start the server | Send a request |
| --- | --- | --- |
| [Read a JSON body](http/json.js) | `offscript serve examples/http/json.js` | `curl --json '{"name":"Ada"}' http://127.0.0.1:8000/` |
| [Stream five chunks](http/stream.js) | `offscript serve examples/http/stream.js` | `curl -N http://127.0.0.1:8000/` |

The [proxy](http/proxy.js) forwards a POST to the JSON server. Run these in
separate terminals, then repeat the JSON request above.

```sh
offscript serve --listen 127.0.0.1:8081 examples/http/json.js
offscript serve examples/http/proxy.js
```

## Run a Nuxt application

The [Nuxt example](nuxt/) renders a Vue page and calls a server route from
the browser. Build it with Node and npm, then serve the generated module
with Offscript.

## Embed Offscript in Rust

These use the [experimental sandbox SDK](../docs/rust-sandboxes.md) from
this checkout. Start with the first example and pick the others by use case.

| Example | Run |
| --- | --- |
| [Give two callers independent state](sandbox.rs) | `cargo run --release --example sandbox` |
| [Limit compilation and execution of a discount rule](restricted_sandbox.rs) | `cargo run --release --features sandbox-tier0 --example restricted_sandbox` |
| [Publish an app and evaluate a formula](published_sandbox.rs) | `cargo run --release --features sandbox-tier0 --example published_sandbox` |

## Build a desktop app

[Swatch](swatch/README.md) turns a color into a palette. Try its CLI first.
The same TypeScript drives a Tk window and an HTTP server.

```sh
cargo run --release --example swatch -- '#3158df'
```
