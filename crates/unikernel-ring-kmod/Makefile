# SPDX-License-Identifier: GPL-2.0
#
# offscript_ring.ko plus its userspace test and benchmark programs.
#
#   make            module + tests (host, glibc)
#   make module     just offscript_ring.ko
#   make tests      ring_stress_test, ring_vs_kvm_bench, qemu_init
#   make clean
#
KDIR ?= /nix/store/y86hh7dww9zc1a7bjbljzvaz9djlngf3-linux-7.3.8-dev/lib/modules/7.3.8/build
MAKE_BIN ?= /nix/store/07cyn5i8qazrk1cf27qvqnxq2lkp7ycb-gnumake-4.4.1/bin
export PATH := $(MAKE_BIN):$(PATH)

HERE := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
OUT ?= $(HERE)/build
CC_USER ?= gcc
# Kbuild links the module with `ld -r`. On NixOS `ld` can resolve to a linker
# that rejects relocatable output (wild), so name binutils' ld.bfd.
KMOD_LD ?= ld.bfd
USER_CFLAGS ?= -O2 -g -Wall -Wextra -Wno-unused-parameter -std=gnu11 -pthread -I$(HERE)/include

.PHONY: all module tests clean

all: module tests

module:
	@mkdir -p $(OUT)/kmod
	@cp -u $(HERE)/src/Kbuild $(HERE)/src/*.c $(HERE)/src/*.S $(HERE)/src/*.h $(OUT)/kmod/
	@cp -u $(HERE)/include/offscript_ring.h $(OUT)/kmod/
	$(MAKE) -C $(KDIR) M=$(OUT)/kmod LD=$(KMOD_LD) modules
	@cp $(OUT)/kmod/offscript_ring.ko $(OUT)/offscript_ring.ko

tests: $(OUT)/ring_stress_test $(OUT)/ring_vs_kvm_bench $(OUT)/qemu_init

$(OUT)/ring_stress_test: $(HERE)/tests/ring_stress_test.c $(HERE)/tests/ring_test_util.h $(HERE)/include/offscript_ring.h
	@mkdir -p $(OUT)
	$(CC_USER) $(USER_CFLAGS) -o $@ $<

$(OUT)/ring_vs_kvm_bench: $(HERE)/tests/ring_vs_kvm_bench.c $(HERE)/tests/ring_test_util.h $(HERE)/include/offscript_ring.h
	@mkdir -p $(OUT)
	$(CC_USER) $(USER_CFLAGS) -o $@ $<

$(OUT)/qemu_init: $(HERE)/tests/qemu_init.c
	@mkdir -p $(OUT)
	$(CC_USER) $(USER_CFLAGS) -o $@ $<

clean:
	rm -rf $(OUT)
