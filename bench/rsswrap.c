// Runs a command and writes its peak resident set size (KiB) and CPU time to a
// file. scripts/bench.py puts it between its own process and the measured one:
// the kernel counts a child's resident set from before it execs, so a child
// forked by the (30 MiB) Python harness, or by `perf stat`, would never report
// less than that.
//   rsswrap OUT command [args...]      OUT: "<maxrss KiB> <user s> <system s>"
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 3) return 2;
    pid_t pid = fork();
    if (pid == 0) {
        execvp(argv[2], argv + 2);
        perror(argv[2]);
        _exit(127);
    }
    int status;
    struct rusage usage;
    if (wait4(pid, &status, 0, &usage) < 0) return 126;
    FILE *out = fopen(argv[1], "w");
    if (out) {
        fprintf(out, "%ld %ld.%06ld %ld.%06ld\n", usage.ru_maxrss, (long)usage.ru_utime.tv_sec,
                (long)usage.ru_utime.tv_usec, (long)usage.ru_stime.tv_sec, (long)usage.ru_stime.tv_usec);
        fclose(out);
    }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
