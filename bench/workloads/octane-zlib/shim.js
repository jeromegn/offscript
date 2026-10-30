// zlib-data.js evaluates Emscripten output that probes for a shell (`print`,
// `read`) and for Node (`require`). Declare the two names so the probe finds
// "a shell without file access" on every engine, as the Zoo copies do.
var read, require;
