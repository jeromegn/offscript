// typescript-compiler.js picks its I/O host with `typeof ActiveXObject` and
// `typeof require === "function"` (Node). Declare `require` so that no
// engine's own module loader is picked up, and the probe is the same on all.
var read, require;
