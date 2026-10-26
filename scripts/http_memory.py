"""Linux process/guest residency accounting, shared by HTTP profiling tools.

Sampling allocates in the observer, not on application dispatch. It never reads
heap contents or requests a collection. All OS/worker snapshots are successive,
not atomic. RSS counts mapping aliases; PSS accounts for shared physical pages.
"""
import json
import ctypes
import fcntl
import os
import platform
import re
import struct
import time
import urllib.request
from pathlib import Path

def resident(pid, base, length):
    page=os.sysconf('SC_PAGE_SIZE')
    assert base%page==0
    count=(length+page-1)//page
    with open(f'/proc/{pid}/pagemap','rb',buffering=0) as f:
        f.seek(base//page*8); raw=f.read(count*8)
    assert len(raw)==count*8
    return sum(bool(n[0]&(1<<63)) for n in struct.iter_unpack('Q',raw))*page

def mappings(pid):
    text=Path(f'/proc/{pid}/smaps').read_text(); result=[]
    for line in text.splitlines():
        if re.match(r'^[0-9a-f]+-[0-9a-f]+ ',line):
            parts=line.split(None,5);lo,hi=(int(s,16) for s in parts[0].split('-'))
            result.append({'start':lo,'end':hi,'perms':parts[1],'offset':int(parts[2],16),'device':parts[3],'inode':int(parts[4]),'path':parts[5] if len(parts)>5 else ''})
        elif line.startswith(('Rss:', 'Pss:', 'Private_Dirty:', 'Private_Clean:',
                              'Shared_Dirty:', 'Shared_Clean:', 'Anonymous:', 'Swap:',
                              'LazyFree:', 'AnonHugePages:', 'Locked:', 'SwapPss:')):
            key,val=line.split(':',1);result[-1][key]=int(val.split()[0])*1024
    return result


def get_details(base):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(base + '/__ferroscript/diagnostics/memory', timeout=30) as response:
        result = json.load(response)
    assert result['forced_gc'] is False
    return result


def regions(details):
    result = []
    page = os.sysconf('SC_PAGE_SIZE')
    for worker, row in enumerate(details['workers']):
        if row['engine'] != 'wasm':
            continue
        for kind, address, length in [('gc', 'gc_heap_base', 'gc_heap_capacity_bytes'),
                                      ('linear', 'linear_memory_base', 'linear_memory_bytes')]:
            start, size = row[address], row[length]
            assert start % page == 0 and size >= 0
            if size:
                assert start > 0
                result.append((start, start + ((size + page - 1) // page) * page, worker, kind))
    result.sort()
    assert all(a[1] <= b[0] for a, b in zip(result, result[1:])), 'overlapping guest regions'
    return result


def zero_page_ranges(fd, start, end):
    """Read-only PAGEMAP_SCAN; shared zero PTEs are present but excluded from RSS.

    No write-protection flags are set. Unlike raw pagemap PFNs, this interface
    can identify zero pages without CAP_SYS_ADMIN on supported Linux kernels.
    """
    if platform.machine() not in ('x86_64', 'aarch64', 'riscv64'):
        raise OSError('PAGEMAP_SCAN ioctl encoding not verified for this architecture')
    vector = ((ctypes.c_uint64 * 3) * 256)()
    mask = (1 << 3) | (1 << 5)  # PAGE_IS_PRESENT | PAGE_IS_PFNZERO
    result = []
    while start < end:
        # struct pm_scan_arg: twelve u64 fields; flags=0 means observation only.
        arg = bytearray(struct.pack('=12Q', 96, 0, start, end, 0,
                        ctypes.addressof(vector), len(vector), 0, 0, mask, 0, mask))
        count = fcntl.ioctl(fd, 0xc0606610, arg)
        walked = struct.unpack('=12Q', arg)[4]
        if not start < walked <= end or not 0 <= count <= len(vector):
            raise RuntimeError('invalid PAGEMAP_SCAN progress')
        for lo, hi, flags in vector[:count]:
            if not start <= lo < hi <= walked or flags & mask != mask:
                raise RuntimeError('invalid PAGEMAP_SCAN zero-page range')
            result.append((lo, hi))
        start = walked
    return result


def page_partition(pid, maps, executable, ranges, zero_info=None):
    """Disjoint mapping RSS: guest pages take precedence over compiled backing.

    Read page-table presence, not the bytes themselves. Clean linear-memory
    pages are guest data even when backed by the compiled image. COW pages in
    the module's own mapping remain module data/code, not host allocator data.
    Shared zero pages are excluded when PAGEMAP_SCAN is supported. Otherwise
    zero_info explicitly marks the present-PTE counts as potentially inflated.
    Zero-RSS VMAs are skipped; concurrent changes are possible.
    """
    if zero_info is None:
        zero_info = {}
    zero_info.update(available=True, excluded_present_bytes=0)
    page = os.sysconf('SC_PAGE_SIZE')
    categories = dict.fromkeys(['guest_gc', 'guest_linear', 'compiled_wasm_code',
        'compiled_wasm_data', 'native_executable_code', 'native_executable_data',
        'other_file_code', 'other_file_data', 'host_anonymous', 'other'], 0)
    guests = {(w, kind): {'resident_bytes': 0, 'file_backed_resident_bytes': 0,
                         'private_or_anonymous_resident_bytes': 0, 'swapped_bytes': 0}
              for _, _, w, kind in ranges}
    # Preserve page addresses only for guest subspace attribution (bounded by
    # resident guest pages); never store all host PTEs in the report.
    guest_pages = []
    for lo, hi, _, _ in ranges:
        covered = sum(max(0, min(hi, m['end']) - max(lo, m['start'])) for m in maps)
        if covered != hi - lo:
            raise RuntimeError('guest range is not fully mapped; heap may have moved')
    with open(f'/proc/{pid}/pagemap', 'rb', buffering=0) as f:
        for m in maps:
            if not m.get('Rss', 0) and not m.get('Swap', 0):
                continue
            zeros = []
            if zero_info['available']:
                try:
                    zeros = zero_page_ranges(f.fileno(), m['start'], m['end'])
                except OSError as e:
                    zero_info.update(available=False, error=str(e))
            zero_index = 0
            overlaps = [r for r in ranges if r[0] < m['end'] and r[1] > m['start']]
            f.seek(m['start'] // page * 8)
            count = (m['end'] - m['start']) // page
            for offset in range(0, count, 65536):
                n = min(65536, count - offset)
                raw = f.read(n * 8)
                if len(raw) != n * 8:
                    raise RuntimeError('short pagemap read')
                for i, (pte,) in enumerate(struct.iter_unpack('Q', raw)):
                    if not pte & ((1 << 63) | (1 << 62)):
                        continue
                    address = m['start'] + (offset + i) * page
                    while zero_index < len(zeros) and address >= zeros[zero_index][1]:
                        zero_index += 1
                    if zero_index < len(zeros) and zeros[zero_index][0] <= address < zeros[zero_index][1]:
                        zero_info['excluded_present_bytes'] += page
                        continue
                    region = next((r for r in overlaps if r[0] <= address < r[1]), None)
                    if region:
                        _, _, worker, kind = region
                        row = guests[worker, kind]
                        if pte & (1 << 62):
                            row['swapped_bytes'] += page
                            continue
                        row['resident_bytes'] += page
                        row['file_backed_resident_bytes' if pte & (1 << 61) else
                            'private_or_anonymous_resident_bytes'] += page
                        category = 'guest_' + kind
                        guest_pages.append((address, worker, kind))
                    elif not pte & (1 << 63):
                        continue
                    else:
                        path = m['path']
                        if path.startswith('/memfd:ferroscript-compiled'):
                            prefix = 'compiled_wasm'
                        elif path == str(executable):
                            prefix = 'native_executable'
                        elif not pte & (1 << 61):
                            categories['host_anonymous'] += page
                            continue
                        elif path.startswith('/'):
                            prefix = 'other_file'
                        else:
                            prefix = None
                        category = prefix + ('_code' if 'x' in m['perms'] else '_data') if prefix else 'other'
                    categories[category] += page
    return categories, guests, guest_pages


def snapshot(pid, base, executable, attempts=3):
    """Bracket a page scan with worker snapshots; retry guest remaps/growth.

    Heap switching during GC invalidates active/reserve attribution, but not
    total heap residency. Repeated growth yields unavailable data, never stale
    addresses silently presented as a measurement.
    """
    start = time.monotonic()
    error = None
    for attempt in range(attempts):
        before = get_details(base)
        assert before['pid'] == pid
        ranges = regions(before)
        maps = mappings(pid)
        zero_info = {}
        try:
            categories, guests, pages = page_partition(pid, maps, executable, ranges, zero_info)
        except RuntimeError as e:
            error = str(e)
            continue
        after = get_details(base)
        if ranges != regions(after):
            error = 'guest base/capacity changed during scan'
            continue
        cache = compiled_file_cache(pid, maps)
        rows = []
        page = os.sysconf('SC_PAGE_SIZE')
        for index, (a, b) in enumerate(zip(before['workers'], after['workers'])):
            if a['engine'] != 'wasm':
                rows.append({'engine': a['engine'], 'guest_residency': None})
                continue
            row = {'engine': 'wasm', 'gc': guests[index, 'gc'], 'linear': guests[index, 'linear']}
            stable = (a['gc_events']['collections'] == b['gc_events']['collections']
                      and a['gc_space_ranges'] == b['gc_space_ranges'])
            row['semispace_residency_valid'] = stable
            row['semispace_resident_bytes'] = None
            if stable and a['gc_space_ranges'] is not None:
                row['semispace_resident_bytes'] = [
                    sum(page for addr, w, kind in pages if w == index and kind == 'gc'
                        and a['gc_heap_base'] + lo <= addr < a['gc_heap_base'] + lo + size)
                    for lo, size in a['gc_space_ranges']]
            rows.append(row)
        totals = {key: sum(m.get(key, 0) for m in maps) for key in
                  ['Rss', 'Pss', 'Anonymous', 'Private_Dirty', 'Private_Clean',
                   'Shared_Dirty', 'Shared_Clean', 'Swap', 'SwapPss', 'AnonHugePages', 'LazyFree', 'Locked']}
        outside = sum(c['unmapped_cached_bytes'] for c in cache)
        return {'available': True, 'attempts': attempt + 1,
            'sampling_seconds': time.monotonic() - start,
            'before': before, 'after': after, 'workers': rows,
            'resident_partition_bytes': categories,
            'zero_page_filter': zero_info,
            'pagemap_rss_bytes': sum(categories.values()), 'smaps_totals_bytes': totals,
            'rss_scan_delta_bytes': sum(categories.values()) - totals['Rss'],
            'virtual_mapped_bytes': sum(m['end'] - m['start'] for m in maps),
            'inaccessible_virtual_bytes': sum(m['end'] - m['start'] for m in maps if m['perms'][:3] == '---'),
            'compiled_file_cache': cache,
            'rss_plus_unmapped_compiled_cache_bytes': totals['Rss'] + outside,
            'mappings': maps}
    return {'available': False, 'attempts': attempts, 'error': error,
            'sampling_seconds': time.monotonic() - start}


def compiled_file_cache(pid, maps):
    """Resident compiled-file backing, with pages already in process RSS removed.

    mincore reports file-cache residency; pagemap reports process mappings. A
    MAP_PRIVATE view with no reads lets us inspect backing without faulting it
    in. Only present *file* PTEs overlap that backing: private dirty linear-memory
    copies are distinct physical pages. Deduplicate aliases by file-page offset.
    These are successive snapshots, not an atomic process/system memory census.
    """
    import ctypes, mmap
    libc=ctypes.CDLL(None,use_errno=True)
    libc.mincore.argtypes=[ctypes.c_void_p,ctypes.c_size_t,ctypes.POINTER(ctypes.c_ubyte)]
    libc.mincore.restype=ctypes.c_int
    page=os.sysconf('SC_PAGE_SIZE');seen=set();rows=[]
    with open(f'/proc/{pid}/pagemap','rb',buffering=0) as pagemap:
        for entry in Path(f'/proc/{pid}/fd').iterdir():
            try:label=os.readlink(entry)
            except FileNotFoundError:continue
            if not label.startswith('/memfd:ferroscript-compiled'):continue
            with entry.open('rb') as file:
                stat=os.fstat(file.fileno());key=(stat.st_dev,stat.st_ino)
                if key in seen:continue
                seen.add(key);size=stat.st_size;count=(size+page-1)//page
                if not size:continue
                with mmap.mmap(file.fileno(),size,flags=mmap.MAP_PRIVATE,prot=mmap.PROT_READ|mmap.PROT_WRITE) as view:
                    cell=ctypes.c_char.from_buffer(view);address=ctypes.addressof(cell);del cell
                    bits=(ctypes.c_ubyte*count)()
                    if libc.mincore(address,size,bits)!=0:raise OSError(ctypes.get_errno(),'mincore compiled image')
                    cached={i for i,bit in enumerate(bits) if bit&1}
                mapped=set()
                for m in maps:
                    major,minor=(int(x,16) for x in m['device'].split(':'))
                    if (os.makedev(major,minor),m['inode'])!=key:continue
                    first=m['offset']//page
                    pages=min((m['end']-m['start'])//page,max(0,count-first))
                    pagemap.seek(m['start']//page*8)
                    for start in range(0,pages,65536):
                        n=min(65536,pages-start);raw=pagemap.read(n*8)
                        assert len(raw)==n*8
                        for i,(pte,) in enumerate(struct.iter_unpack('Q',raw)):
                            if pte&(1<<63) and pte&(1<<61):mapped.add(first+start+i)
                rows.append({'inode':stat.st_ino,'file_bytes':size,
                    'allocated_file_bytes':stat.st_blocks*512,'cached_bytes':len(cached)*page,
                    'mapped_clean_bytes':len(cached&mapped)*page,
                    'unmapped_cached_bytes':len(cached-mapped)*page})
    return rows


def resident_categories(maps, executable):
    """Partition smaps RSS by backing; anonymous COW pages are counted separately.

    Without guest addresses, anonymous pages cannot be split reliably into GC,
    host allocator, and thread stacks. Heap capacity metrics are not RSS.
    """
    result = {}
    for row in maps:
        rss = row.get('Rss', 0)
        anonymous = row.get('Anonymous', 0)
        assert 0 <= anonymous <= rss
        result['anonymous'] = result.get('anonymous', 0) + anonymous
        path = row['path']
        if path.startswith('/memfd:ferroscript-compiled'):
            category = 'compiled_wasm_code' if 'x' in row['perms'] else 'compiled_wasm_data'
        elif path == str(executable):
            category = 'native_executable_code' if 'x' in row['perms'] else 'native_executable_data'
        elif path.startswith('/'):
            category = 'other_file_code' if 'x' in row['perms'] else 'other_file_data'
        else:
            category = 'other'
        result[category] = result.get(category, 0) + rss - anonymous
    assert sum(result.values()) == sum(row.get('Rss', 0) for row in maps)
    return result

