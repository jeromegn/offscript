# Nuxt on Offscript

Build with Node.js 24 and npm. Use an HTTP-enabled Offscript CLI from this branch
to run the production server. Run these commands in `examples/nuxt`.

## Standard Nuxt build

```sh
npm install
npm run build
npm start
```

The start script runs `HOST=127.0.0.1 offscript run --node .output/server/index.mjs`.
Nitro opens the HTTP listener. Only run trusted apps in Node compatibility mode.

Open [the greeting page](http://127.0.0.1:3000/?name=Alice). The HTML contains
“Hello Alice”. Click **Call API** after hydration to see “Hello Browser”.
Try a JSON request from another terminal.

```sh
curl -i -H 'Content-Type: application/json' -H 'X-Request-Id: 42' \
  -d '{"name":"Alice"}' http://127.0.0.1:3000/api/echo
```

Expect status 201 and `{"name":"Alice","id":"42"}`.

## Fetch handler

Stop the server, then rebuild to use Offscript’s HTTP workers.

```sh
npm run build:fetch
npm run start:fetch
```

Open [the same page on port 8000](http://127.0.0.1:8000/?name=Alice).
This build uses [a Nitro entry point](offscript.mjs) that passes each request
to the app and embeds the client assets. It buffers incoming request bodies.
`offscript serve .output/server/index.mjs` owns the listener.

Both builds replace `.output`. Use the start command matching the last build.
