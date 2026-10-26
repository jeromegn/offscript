#!/usr/bin/env python3
"""Check backing-page accounting without faulting or double-counting file pages."""
import importlib.util
import json
import mmap
import os
from pathlib import Path

path = Path(__file__).with_name("profile-http-memory.py")
spec = importlib.util.spec_from_file_location("http_memory_profile", path)
profile = importlib.util.module_from_spec(spec)
spec.loader.exec_module(profile)
page = os.sysconf("SC_PAGE_SIZE")
fd = os.memfd_create("ferroscript-compiled-counter-test", os.MFD_CLOEXEC)
os.ftruncate(fd, 4 * page)
views = []
rows = []

def check(stage, cached, mapped):
    values = profile.compiled_file_cache(os.getpid(), profile.mappings(os.getpid()))
    assert len(values) == 1, values
    value = values[0]
    assert value["cached_bytes"] == cached * page, (stage, value)
    assert value["mapped_clean_bytes"] == mapped * page, (stage, value)
    assert value["unmapped_cached_bytes"] == (cached - mapped) * page, (stage, value)
    rows.append({"stage": stage, **value})

try:
    check("untouched backing", 0, 0)
    os.pwrite(fd, b"x", page)
    check("written backing outside RSS", 1, 0)
    for _ in range(2):
        view = mmap.mmap(fd, 4 * page, flags=mmap.MAP_PRIVATE,
                         prot=mmap.PROT_READ | mmap.PROT_WRITE)
        views.append(view)
        assert view[page] == ord("x")
    check("two clean aliases counted once", 1, 1)
    views[0][page] = ord("a")
    check("one private dirty copy and one clean alias", 1, 1)
    views[1][page] = ord("b")
    check("both aliases private dirty; backing outside RSS", 1, 0)
    assert views[0][page] == ord("a") and views[1][page] == ord("b")
    assert os.pread(fd, 1, page) == b"x"
finally:
    for view in views:
        view.close()
    os.close(fd)
print(json.dumps({"complete": True, "stages": rows}, indent=2))

# Guest range precedence: a clean compiled alias is guest data; a COW alias
# is also guest data, never compiled data or host allocator memory.
import ctypes
from unittest.mock import patch
helper = profile.memory
fd = os.memfd_create('ferroscript-compiled-guest-test', os.MFD_CLOEXEC)
os.ftruncate(fd, 4 * page)
os.pwrite(fd, b'x', page)
view = mmap.mmap(fd, 4 * page, flags=mmap.MAP_PRIVATE,
                 prot=mmap.PROT_READ | mmap.PROT_WRITE)
cell = ctypes.c_char.from_buffer(view)
base = ctypes.addressof(cell)
del cell
assert view[page] == ord('x')
ranges = [(base, base + 4 * page, 0, 'linear')]
try:
    for cow in [False, True]:
        if cow: view[page] = ord('y')
        categories, guests, pages = helper.page_partition(os.getpid(), helper.mappings(os.getpid()),
                                                          Path('/proc/self/exe').resolve(), ranges)
        assert categories['guest_linear'] == page, (cow, guests)
        assert guests[0, 'linear']['resident_bytes'] == page
        assert guests[0, 'linear']['file_backed_resident_bytes'] == (0 if cow else page)
        assert guests[0, 'linear']['private_or_anonymous_resident_bytes'] == (page if cow else 0)
        assert len(pages) == 1
        assert categories['compiled_wasm_data'] == 0
        without_guest, _, _ = helper.page_partition(os.getpid(), helper.mappings(os.getpid()),
                                                    Path('/proc/self/exe').resolve(), [])
        assert without_guest['compiled_wasm_data'] == page, 'module-owned COW pages are still module data'
finally:
    view.close(); os.close(fd)

# Bracketing must retry growth and must not silently return a stale scan.
def details(capacity):
    return {'pid': 123, 'forced_gc': False, 'workers': [{'engine': 'wasm',
        'gc_heap_base': page, 'gc_heap_capacity_bytes': capacity,
        'linear_memory_base': 16 * page, 'linear_memory_bytes': page,
        'gc_events': {'collections': 0}, 'gc_space_ranges': None}]}
partition = ({'guest_gc': page, 'guest_linear': page},
             {(0, k): {'resident_bytes': page} for k in ['gc', 'linear']}, [])
with patch.object(helper, 'mappings', return_value=[]), \
     patch.object(helper, 'page_partition', return_value=partition), \
     patch.object(helper, 'compiled_file_cache', return_value=[]):
    with patch.object(helper, 'get_details', side_effect=[details(page), details(2*page), details(2*page), details(2*page)]):
        result = helper.snapshot(123, '', Path('/fake'))
        assert result['available'] and result['attempts'] == 2
    with patch.object(helper, 'get_details', side_effect=[details(page), details(2*page)]*3):
        result = helper.snapshot(123, '', Path('/fake'))
        assert not result['available'] and result['attempts'] == 3
print('Guest precedence, COW residency, untouched pages and growth bracketing: passed')

# Read-faulted anonymous memory uses the shared zero page, which has present
# PTEs but contributes no per-process RSS. Keep one written page so the VMA is
# included in the scan; the other 63 pages must not inflate guest residency.
view = mmap.mmap(-1, 64 * page, flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS,
                 prot=mmap.PROT_READ | mmap.PROT_WRITE)
view.madvise(mmap.MADV_NOHUGEPAGE)
cell = ctypes.c_char.from_buffer(view)
base = ctypes.addressof(cell)
del cell
try:
    assert sum(view[i * page] for i in range(64)) == 0
    view[0] = 1
    info = {}
    categories, guests, _ = helper.page_partition(os.getpid(), helper.mappings(os.getpid()),
        Path('/proc/self/exe').resolve(), [(base, base + 64 * page, 0, 'gc')], info)
    if info['available']:
        assert categories['guest_gc'] == page, (categories, info)
        assert guests[0, 'gc']['resident_bytes'] == page
        assert info['excluded_present_bytes'] >= 63 * page
        print('Shared zero pages excluded from resident guest/host counts: passed')
    else:
        print('Shared zero-page test unavailable:', info['error'])
    with patch.object(helper, 'zero_page_ranges', side_effect=OSError('unsupported ioctl')):
        fallback = {}
        categories, _, _ = helper.page_partition(os.getpid(), helper.mappings(os.getpid()),
            Path('/proc/self/exe').resolve(), [(base, base + 64 * page, 0, 'gc')], fallback)
        assert not fallback['available'] and fallback['error']
        assert categories['guest_gc'] == 64 * page
finally:
    view.close()
