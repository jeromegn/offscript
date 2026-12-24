# Nuxt on Offscript

Build with Node.js 24 and npm. Use an HTTP-enabled Offscript CLI from this branch
to run the production server. Run these commands in `examples/nuxt`.

## Standard Nuxt build

```sh
npm install
npm run build
npm start
```

The start script runs `offscript serve .output/server/index.mjs`.
Offscript detects Nitro's Node server and captures its `listen()` call.
Use `npm start -- --workers 2` to run two workers on the same port.
Only serve trusted apps. Automatic detection allows read-only project files,
a limited environment and outbound HTTP. Use `npm start -- --node` if the
app requires host environment variables or writes to disk.

Open [the greeting page](http://127.0.0.1:8000/?name=Alice). The HTML contains
“Hello Alice”. Click **Call API** after hydration to see “Hello Browser”.
Try a JSON request from another terminal.

```sh
curl -i -H 'Content-Type: application/json' -H 'X-Request-Id: 42' \
  -d '{"name":"Alice"}' http://127.0.0.1:8000/api/echo
```

Expect status 201 and `{"name":"Alice","id":"42"}`.

## Fetch handler

Stop the server, then rebuild to use the Web Fetch API.

```sh
npm run build:fetch
npm run start:fetch
```

Open [the same page on port 8000](http://127.0.0.1:8000/?name=Alice).
This build uses [a Nitro entry point](offscript.mjs) that passes each request
to the app and embeds the client assets. It buffers incoming request bodies.
`offscript serve --fetch .output/server/index.mjs` disables Node detection.

Both builds replace `.output`. Use the start command matching the last build.
