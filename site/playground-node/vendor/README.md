The SHA-256 module comes from [@noble/hashes 2.0.1](https://www.npmjs.com/package/@noble/hashes/v/2.0.1)
under the [MIT license](LICENSE-noble-hashes). The playground worker uses it
for Web Crypto digests and the guest adapter uses it for `node:crypto`.
To reproduce the checked-in file, run these commands
from this directory.

```sh
dest="$PWD"
work="$(mktemp -d)"
cd "$work"
npm pack @noble/hashes@2.0.1 --ignore-scripts
tar xzf noble-hashes-2.0.1.tgz
echo 'export { sha256 } from "./package/sha2.js";' > guest.js
npx --yes esbuild@0.27.2 guest.js --bundle --format=esm --target=es2022 --legal-comments=none --outfile=sha256.js
cp sha256.js "$dest/"
cp package/LICENSE "$dest/LICENSE-noble-hashes"
```
