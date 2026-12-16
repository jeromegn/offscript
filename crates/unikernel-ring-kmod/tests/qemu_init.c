// SPDX-License-Identifier: MIT
/*
 * /init for the offscript_ring QEMU test VM (scripts/test-in-qemu.sh).
 *
 * Loads offscript_ring.ko, runs the programs named on the kernel command line
 * (ringtest="..." ringbench="..."), unloads the module, checks the module's
 * leak counters and every kernel log line printed after the load for
 * oopses, warnings, lockups and stalls, prints one QEMU_TEST_RESULT line and
 * powers off.
 */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <net/if.h>
#include <sys/ioctl.h>
#include <sys/klog.h>
#include <sys/socket.h>
#include <sys/mount.h>
#include <sys/reboot.h>
#include <sys/stat.h>
#include <sys/syscall.h>
#include <sys/wait.h>
#include <unistd.h>

static int failures;

static void fail(const char *what)
{
	printf("QEMU_INIT: FAIL: %s\n", what);
	failures++;
}

static char *read_file(const char *path)
{
	static char buf[8192];
	int fd = open(path, O_RDONLY);
	ssize_t n;

	if (fd < 0)
		return NULL;
	n = read(fd, buf, sizeof(buf) - 1);
	close(fd);
	if (n < 0)
		return NULL;
	buf[n] = 0;
	return buf;
}

/* Value of key="..." or key=... on the kernel command line. */
static char *cmdline_arg(const char *key)
{
	static char out[1024];
	char *c = read_file("/proc/cmdline"), *p;
	size_t klen = strlen(key);

	if (!c)
		return NULL;
	for (p = c; (p = strstr(p, key)); p++) {
		char *v, *e;

		if ((p != c && p[-1] != ' ') || p[klen] != '=')
			continue;
		v = p + klen + 1;
		if (*v == '"') {
			v++;
			e = strchr(v, '"');
		} else {
			e = v + strcspn(v, " \n");
		}
		if (!e)
			e = v + strlen(v);
		snprintf(out, sizeof(out), "%.*s", (int)(e - v), v);
		return out;
	}
	return NULL;
}

static int run_prog(const char *line)
{
	char buf[1024], *argv[32];
	int argc = 0, status;
	pid_t pid;

	snprintf(buf, sizeof(buf), "%s", line);
	for (char *t = strtok(buf, " "); t && argc < 31; t = strtok(NULL, " "))
		argv[argc++] = t;
	argv[argc] = NULL;
	if (!argc)
		return 0;
	printf("QEMU_INIT: running:");
	for (int i = 0; i < argc; i++)
		printf(" %s", argv[i]);
	printf("\n");
	fflush(stdout);
	pid = fork();
	if (pid == 0) {
		execv(argv[0], argv);
		perror("execv");
		_exit(127);
	}
	if (waitpid(pid, &status, 0) < 0)
		return -1;
	if (WIFSIGNALED(status)) {
		printf("QEMU_INIT: %s killed by signal %d\n", argv[0], WTERMSIG(status));
		return -1;
	}
	printf("QEMU_INIT: %s exited %d\n", argv[0], WEXITSTATUS(status));
	return WEXITSTATUS(status) ? -1 : 0;
}

/* Bring up the loopback interface: VMM tests run TCP servers on 127.0.0.1. */
static void loopback_up(void)
{
	struct ifreq ifr = { 0 };
	int s = socket(AF_INET, SOCK_DGRAM | SOCK_CLOEXEC, 0);

	if (s < 0)
		return;
	snprintf(ifr.ifr_name, sizeof(ifr.ifr_name), "lo");
	if (ioctl(s, SIOCGIFFLAGS, &ifr) == 0) {
		ifr.ifr_flags |= IFF_UP | IFF_RUNNING;
		if (ioctl(s, SIOCSIFFLAGS, &ifr))
			printf("QEMU_INIT: lo up: %s\n", strerror(errno));
	}
	close(s);
}

static long param(const char *name)
{
	char path[256], *v;

	snprintf(path, sizeof(path), "/sys/module/offscript_ring/parameters/%s", name);
	v = read_file(path);
	return v ? strtol(v, NULL, 10) : -1;
}

static const char *bad_patterns[] = {
	"BUG", "WARNING", "Oops", "general protection", "Call Trace", "RIP:",
	"soft lockup", "hard LOCKUP", "lockup", "detected stall", "rcu: INFO", "Kernel panic",
	"unable to handle", "double fault", "segfault", "still pinned", "leaked",
	"ring-0 fault", "trampoline fault", "Bad page", "bad page", "refcount_t",
	"list_add corruption", "list_del corruption", "UBSAN", "KASAN",
	"scheduling while atomic", "sleeping function called",
	"Uhhuh. NMI", "NMI received for unknown reason", "Dazed and confused",
	NULL,
};

int main(void)
{
	char *log, *line, *ko_path = "/offscript_ring.ko", *prog;
	int fd, size, base;

	mount("proc", "/proc", "proc", 0, NULL);
	mount("sysfs", "/sys", "sysfs", 0, NULL);
	mount("devtmpfs", "/dev", "devtmpfs", 0, NULL);
	mount("tmpfs", "/tmp", "tmpfs", 0, NULL);
	setvbuf(stdout, NULL, _IOLBF, 0);
	printf("QEMU_INIT: start, kernel %s", read_file("/proc/version"));
	loopback_up();

	/* Kernel log offset before the module loads: only scan after it. */
	size = klogctl(10, NULL, 0);
	log = malloc(size + 1);
	base = klogctl(3, log, size);
	if (base < 0)
		base = 0;

	fd = open(ko_path, O_RDONLY);
	if (fd < 0 || syscall(SYS_finit_module, fd, "", 0)) {
		printf("QEMU_INIT: finit_module: %s\n", strerror(errno));
		fail("load module");
		goto out;
	}
	close(fd);
	printf("QEMU_INIT: module loaded\n");

	prog = cmdline_arg("ringtest");
	if (run_prog(prog ? prog : "/ring_stress_test"))
		fail("ring_stress_test");
	prog = cmdline_arg("ringbench");
	if (prog && run_prog(prog))
		fail("ring_vs_kvm_bench");

	printf("QEMU_INIT: leak counters: pinned_pages=%ld table_pages=%ld vms=%ld\n",
	       param("pinned_pages"), param("table_pages"), param("vms"));
	if (param("pinned_pages") != 0 || param("table_pages") != 0 || param("vms") != 0)
		fail("leak counters not zero after all fds closed");

	if (syscall(SYS_delete_module, "offscript_ring", O_NONBLOCK)) {
		printf("QEMU_INIT: delete_module: %s\n", strerror(errno));
		fail("rmmod");
	} else {
		printf("QEMU_INIT: module unloaded\n");
	}

out:
	sleep(1);
	size = klogctl(10, NULL, 0);
	free(log);
	log = malloc(size + 1);
	size = klogctl(3, log, size);
	if (size < 0)
		size = 0;
	log[size] = 0;
	if (base > size)
		base = 0;
	printf("QEMU_INIT: ---- kernel log since module load ----\n");
	for (line = strtok(log + base, "\n"); line; line = strtok(NULL, "\n")) {
		printf("KLOG: %s\n", line);
		for (int i = 0; bad_patterns[i]; i++) {
			if (strstr(line, bad_patterns[i])) {
				fail(line);
				break;
			}
		}
	}
	printf("QEMU_INIT: ---- end kernel log ----\n");
	printf("QEMU_TEST_RESULT: %s (%d failures)\n", failures ? "FAIL" : "PASS", failures);
	fflush(stdout);
	sync();
	reboot(RB_POWER_OFF);
	return 0;
}
