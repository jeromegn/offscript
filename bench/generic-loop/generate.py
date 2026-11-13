#!/usr/bin/env python3
"""Independent UTF-8 loop and operation ablations; no embedder source copied."""
from pathlib import Path
import argparse
p=argparse.ArgumentParser();p.add_argument('--out',type=Path,default=Path('target/generic-loop/drivers'));p.add_argument('--chars',type=int,default=262144);a=p.parse_args();a.out.mkdir(parents=True,exist_ok=True)
encoder='''function encode(text, destination) {
  let read = 0, written = 0;
  while (read < text.length) {
    let code = text.charCodeAt(read), units = 1;
    if (code >= 55296 && code <= 56319) {
      let next = text.charCodeAt(read + 1);
      if (next >= 56320 && next <= 57343) {
        code = 65536 + ((code - 55296) << 10) + next - 56320;
        units = 2;
      } else code = 65533;
    } else if (code >= 56320 && code <= 57343) code = 65533;
    const size = code < 128 ? 1 : code < 2048 ? 2 : code < 65536 ? 3 : 4;
    if (written + size > destination.length) break;
    if (size === 1) destination[written++] = code;
    else if (size === 2) {
      destination[written++] = 192 | (code >> 6);
      destination[written++] = 128 | (code & 63);
    } else if (size === 3) {
      destination[written++] = 224 | (code >> 12);
      destination[written++] = 128 | ((code >> 6) & 63);
      destination[written++] = 128 | (code & 63);
    } else {
      destination[written++] = 240 | (code >> 18);
      destination[written++] = 128 | ((code >> 12) & 63);
      destination[written++] = 128 | ((code >> 6) & 63);
      destination[written++] = 128 | (code & 63);
    }
    read += units;
  }
  return {read: read, written: written};
}
'''
variants={'encode':encoder,
 'hoist-text':encoder.replace('let read = 0, written = 0;', 'let read = 0, written = 0; const length = text.length;').replace('read < text.length','read < length'),
 'hoist-dest':encoder.replace('let read = 0, written = 0;', 'let read = 0, written = 0; const length = destination.length;').replace('size > destination.length','size > length'),
 'no-charcode':encoder.replace('text.charCodeAt(read)', '97'),
 'no-store':encoder.replace('destination[written++] = code;', 'written++;'),
 'no-capacity':encoder.replace('if (written + size > destination.length) break;', ''),
 'no-surrogates':encoder[:encoder.index('    if (code >= 55296')]+encoder[encoder.index('    const size'):],
 'scan':'''function encode(text, destination) { let read = 0, written = 0; while (read < text.length) { written += text.charCodeAt(read); read++; } return {read:read, written:written}; }\n''',
 'fill':'''function encode(text, destination) { let read = 0, written = 0; while (read < destination.length) { destination[read] = read; written += destination[read]; read++; } return {read:read, written:written}; }\n''',
 'hex':'''function encode(text, destination) { let read=0, written=0; while (read < text.length) { let c=text.charCodeAt(read); let high=(c >> 4) & 15, low=c & 15; destination[written++]=high + (high < 10 ? 48 : 87); destination[written++]=low + (low < 10 ? 48 : 87); read++; } return {read:read,written:written}; }\n''',
 'empty':'''function encode(text, destination) { let read=0,written=0; while(read<text.length) { written++; read++; } return {read:read,written:written}; }\n'''}
for kind,seed,units in [('ascii','abcdefghijklmnopqrstuvwxyz012345',32),('mixed','abé€😀xy',8),('ascii-wide','abcdefghijklmnopqrstuvwxyz012345',32)]:
 for shape in ['long','short']:
  length=a.chars if shape=='long' else 64
  calls=1 if shape=='long' else a.chars//length
  for name,body in variants.items():
   if (kind!='ascii' or shape!='long') and name!='encode':continue
   for suffix,reps in [('n',calls),('0',0)]:
    # Fill's denominator is destination elements, so allocate one per input unit.
    capacity=length if name=='fill' else length*4
    expression=f'{seed!r}.repeat({length//units})'
    if kind=='ascii-wide':expression=f"('\\u0100' + {expression}).slice(1)"
    driver=f'''const text = {expression};
const destination = new Uint8Array({capacity});
let digest=0;
for (let call=0;call<{reps};call++) {{ const r=encode(text,destination); digest += r.read + r.written; }}
console.log('BENCH '+digest+' '+destination[0]+' '+destination[destination.length-1]);
'''
    (a.out/f'{name}-{kind}-{shape}.{suffix}.js').write_text(body+driver)
