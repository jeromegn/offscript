// Common engine exec boundary. The timestamp precedes a short pipe write and
// execve; it includes dynamic loading/engine startup but excludes perf setup.
// Build explicitly outside a measurement window; never modify bench/rsswrap.c.
#define _POSIX_C_SOURCE 200809L
#include <errno.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    char *end = NULL;
    long parsed = strtol(argv[1], &end, 10);
    if (!end || *end || parsed < 3 || parsed > INT_MAX) return 2;
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now)) return 3;
    char line[96];
    int length = snprintf(line, sizeof line, "%lld %ld\n",
                          (long long) now.tv_sec * 1000000000LL + now.tv_nsec,
                          (long) getpid());
    if (length <= 0 || length >= (int)sizeof line) return 3;
    ssize_t written;
    do { written = write((int)parsed, line, (size_t)length); } while (written < 0 && errno == EINTR);
    if (written != length) return 3;
    close((int)parsed);
    execve(argv[2], argv + 2, environ);
    perror("exec-stamp execve");
    return 127;
}
