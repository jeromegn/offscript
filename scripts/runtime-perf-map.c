// Wasmtime hardcodes /tmp/perf-PID.map. Keep profiling scratch in the worktree.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int redirected(const char *path, int flags, mode_t mode, const char *symbol) {
    int (*real_open)(const char *, int, ...) = dlsym(RTLD_NEXT, symbol);
    char local[4096];
    const char *dir = getenv("FERROSCRIPT_PROFILE_DIR");
    if (dir && strncmp(path, "/tmp/perf-", 10) == 0) {
        int n = snprintf(local, sizeof(local), "%s/%s", dir, path + 5);
        if (n < 0 || n >= sizeof(local)) { errno = ENAMETOOLONG; return -1; }
        path = local;
    }
    return real_open(path, flags, mode);
}

int open64(const char *path, int flags, ...) {
    mode_t mode = 0;
    if ((flags & O_CREAT) || (flags & O_TMPFILE) == O_TMPFILE) { va_list ap; va_start(ap, flags); mode = va_arg(ap, int); va_end(ap); }
    return redirected(path, flags, mode, "open64");
}

int open(const char *path, int flags, ...) {
    mode_t mode = 0;
    if ((flags & O_CREAT) || (flags & O_TMPFILE) == O_TMPFILE) { va_list ap; va_start(ap, flags); mode = va_arg(ap, int); va_end(ap); }
    return redirected(path, flags, mode, "open");
}
