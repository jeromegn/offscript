# esbuild in the playground

The project worker uses [esbuild-wasm 0.27.2](https://www.npmjs.com/package/esbuild-wasm/v/0.27.2)
to link TypeScript and JavaScript in memory. Offscript type-checks the
original project and interprets the linked program. Single scripts skip
this dependency. The browser client and Wasm binary are unmodified.

Keep the [MIT license](LICENSE.md) and [Go license](LICENSE-Go) alongside
these files. Reproduce the assets from the repository root with the
following commands.

```sh
dest=site/vendor/esbuild
tmp=$(mktemp -d)
curl -fsSL https://registry.npmjs.org/esbuild-wasm/-/esbuild-wasm-0.27.2.tgz -o "$tmp/package.tgz"
echo "96cc5c3c49f07a317ab8f3237addf09ec1f40cbaf1326500b7ba3e98e633b46e  $tmp/package.tgz" | sha256sum -c -
tar -xzf "$tmp/package.tgz" -C "$tmp" package/lib/browser.min.js package/esbuild.wasm package/LICENSE.md
cp "$tmp/package/lib/browser.min.js" "$tmp/package/LICENSE.md" "$dest/"
gzip -9cn "$tmp/package/esbuild.wasm" > "$dest/esbuild.wasm.gz"
curl -fsSL https://raw.githubusercontent.com/golang/go/go1.25.5/LICENSE -o "$dest/LICENSE-Go"
```
