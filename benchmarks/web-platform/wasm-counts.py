#!/usr/bin/env python3
"""Count canonical type definitions, defined functions/globals in core Wasm.
Includes members of explicit recursive groups; function/global imports are
reported separately. Reject unrecognized type encodings rather than guessing.
"""
import json, pathlib, sys
class Reader:
    def __init__(self, data): self.data, self.at = data, 0
    def byte(self):
        value = self.data[self.at]; self.at += 1; return value
    def leb(self):
        value = shift = 0
        while True:
            byte = self.byte(); value |= (byte & 127) << shift
            if byte < 128: return value
            shift += 7
    def name(self):
        length = self.leb(); self.at += length
    def value(self):
        if self.byte() in [0x63, 0x64]: self.leb()
    def limits(self):
        flags = self.leb(); self.leb()
        if flags & 1: self.leb()
    def subtype(self):
        kind = self.byte()
        if kind in [0x4f, 0x50]:
            for _ in range(self.leb()): self.leb()
            kind = self.byte()
        if kind == 0x60:
            for _ in range(self.leb()): self.value()
            for _ in range(self.leb()): self.value()
        elif kind == 0x5f:
            for _ in range(self.leb()): self.value(); self.byte()
        elif kind == 0x5e: self.value(); self.byte()
        else: raise ValueError('unsupported type ' + hex(kind))
def counts(path):
    data = pathlib.Path(path).read_bytes(); assert data[:8] == b'\0asm\x01\0\0\0'
    reader = Reader(data); reader.at = 8
    result = dict(types=0, functions=0, globals=0, imported_functions=0, imported_globals=0)
    while reader.at < len(data):
        section = reader.byte(); size = reader.leb(); end = reader.at + size
        r = Reader(data[reader.at:end]); reader.at = end
        if section == 1:
            for _ in range(r.leb()):
                if r.data[r.at] == 0x4e:
                    r.byte(); n = r.leb()
                else: n = 1
                result['types'] += n
                for _ in range(n): r.subtype()
            assert r.at == len(r.data)
        elif section == 2:
            for _ in range(r.leb()):
                r.name(); r.name(); kind = r.byte()
                if kind == 0: result['imported_functions'] += 1; r.leb()
                elif kind == 1: r.value(); r.limits()
                elif kind == 2: r.limits()
                elif kind == 3: result['imported_globals'] += 1; r.value(); r.byte()
                elif kind == 4: r.byte(); r.leb()
                else: raise ValueError('unsupported import kind ' + str(kind))
            assert r.at == len(r.data)
        elif section == 3: result['functions'] = r.leb()
        elif section == 6: result['globals'] = r.leb()
    return result
if __name__ == '__main__':
    for path in sys.argv[1:]: print(json.dumps(dict(path=path, **counts(path))))
