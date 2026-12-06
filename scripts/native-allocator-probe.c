#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <malloc.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

/* Diagnostic-only allocator statistics. No hooks on allocation paths, no
 * collection/purge/trim, no signal handler. Never preload in timed benchmarks.
 * A private directory and 0600 socket limit access to the observing user.
 * JSON header, then allocator-native JSON (mimalloc/jemalloc) or XML (glibc).
 */
static char path[sizeof(((struct sockaddr_un *)0)->sun_path)];
static int listener = -1;
static char json_buffer[1024 * 1024];
static void write_stats(void *out, const char *text) { fputs(text, out); }
static void *serve_probe(void *unused) {
    (void)unused;
    for (;;) {
        int fd = accept4(listener, NULL, NULL, SOCK_CLOEXEC);
        if (fd < 0) { if (errno == EINTR) continue; return NULL; }
        char command = 0;
        if (read(fd, &command, 1) != 1 || command != 'S') { close(fd); continue; }
        FILE *out = fdopen(fd, "w");
        if (!out) { close(fd); continue; }
        setvbuf(out, NULL, _IONBF, 0);
        Dl_info provider = {0}, aligned = {0};
        dladdr(dlsym(RTLD_DEFAULT, "malloc"), &provider);
        dladdr(dlsym(RTLD_DEFAULT, "posix_memalign"), &aligned);
        int (*mi_version)(void) = dlsym(RTLD_DEFAULT, "mi_version");
        char *(*mi_stats)(size_t, char *) = dlsym(RTLD_DEFAULT, "mi_stats_get_json");
        int (*mallctl)(const char *, void *, size_t *, void *, size_t) = dlsym(RTLD_DEFAULT, "mallctl");
        void (*je_stats)(void (*)(void *, const char *), void *, const char *) = dlsym(RTLD_DEFAULT, "malloc_stats_print");
        const char *kind = mi_version && mi_stats ? "mimalloc" : mallctl && je_stats ? "jemalloc" : "glibc";
        fprintf(out, "{\"pid\":%d,\"allocator\":\"%s\",\"malloc_provider\":\"%s\",\"aligned_provider\":\"%s\",\"forced_reclamation\":false", getpid(), kind, provider.dli_fname, aligned.dli_fname);
        if (mi_version && mi_stats) {
            fprintf(out, ",\"version_number\":%d}\n", mi_version());
            char *result = mi_stats(sizeof(json_buffer), json_buffer);
            fputs(result ? result : "null", out);
        } else if (mallctl && je_stats) {
            const char *version = NULL; size_t size = sizeof(version);
            int error = mallctl("version", &version, &size, NULL, 0);
            fprintf(out, ",\"version\":\"%s\"}\n", error ? "unknown" : version);
            /* Retain general and merged arena statistics, omit per-arena/bin,
             * large-allocation and mutex breakdowns to bound output size. */
            je_stats(write_stats, out, "Jablx");
        } else {
            fputs("}\n", out);
            malloc_info(0, out);
        }
        fclose(out);
    }
}
__attribute__((constructor)) static void start_probe(void) {
    const char *prefix = getenv("OFFSCRIPT_ALLOCATOR_PROBE_PREFIX");
    if (!prefix || !*prefix) return;
    char args[512] = {0};
    int f = open("/proc/self/cmdline", O_RDONLY | O_CLOEXEC);
    if (f >= 0) {
        int n = read(f, args, sizeof(args)-1); close(f);
        for (int i=0; i<n; i++) if (!args[i]) args[i]=' ';
        if (strstr(args, "--internal-compile-http")) return;
    }
    if (snprintf(path, sizeof(path), "%s.%d", prefix, getpid()) >= (int)sizeof(path)) { path[0]=0; return; }
    listener = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
    if (listener < 0) return;
    struct sockaddr_un address = {.sun_family=AF_UNIX};
    strcpy(address.sun_path, path);
    if (bind(listener, (struct sockaddr *)&address, sizeof(address)) || chmod(path, 0600) || listen(listener, 2)) {
        close(listener); listener=-1; return;
    }
    pthread_t thread;
    if (pthread_create(&thread, NULL, serve_probe, NULL)) { close(listener); listener=-1; return; }
    pthread_detach(thread);
}
__attribute__((destructor)) static void stop_probe(void) {
    if (listener >= 0) close(listener);
    if (path[0]) unlink(path);
}
