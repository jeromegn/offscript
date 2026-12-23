# Swatch

Generate eleven shades of an accent color and copy them as CSS variables.
The middle shade keeps the exact color you chose.

[palette.ts](palette.ts) drives all three interfaces. The Rust CLI and desktop
window embed the experimental [sandbox API](../../docs/rust-sandboxes.md)
from this checkout. The HTTP service runs on the released Offscript v0.1.1 CLI.

## Generate a stylesheet

From the repository root, build with the pinned Rust toolchain and pass a
six-digit color. Quote a leading `#` in a shell.

```sh
cargo build --release --example swatch
target/release/examples/swatch '#3158df' > accent.css
```

## Open a desktop window

Install Tk 8.6 or newer with `wish` on your path. On Debian or Ubuntu the
package is `tk`. On macOS, Homebrew supplies it in `tcl-tk`.

```sh
target/release/examples/swatch --window
```

Click the color next to **Base color** to use the platform picker, or type a
hex value and press Enter. Click any shade to copy its hex code. **Copy CSS**
copies the entire stylesheet.

Tk handles widgets and the clipboard in a separate process. The Rust host
keeps one TypeScript sandbox open and sends it only the selected color.
The desktop version uses no browser, DOM or local HTTP listener. The window
has been tested on Linux. macOS testing is still pending.

## Serve CSS and JSON

Join the shared script and the [HTTP handler](http.ts) in a single TypeScript
entry. This keeps the palette source usable in the SDK's single-script mode.

```sh
mkdir -p target/swatch
cat examples/swatch/palette.ts examples/swatch/http.ts > target/swatch/server.ts
offscript compile --runtime http target/swatch/server.ts -o target/swatch/server
target/swatch/server --listen 127.0.0.1:8000
```

In a second terminal, request CSS for a stylesheet or JSON for an array
of eleven hex colors.

```sh
curl -fsS http://127.0.0.1:8000/3158df.css
curl -fsS http://127.0.0.1:8000/3158df.json
```

The resulting server executable needs neither Rust nor Tk on a compatible
host. You can also run `offscript serve target/swatch/server.ts` during development.
