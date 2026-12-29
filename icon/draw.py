"""The icon of rbx: kit's fox with every colour reversed. Reads kit.ico, writes rbx.ico: python draw.py ../../kit/icon/kit.ico"""
from PIL import Image, ImageChops
import io, struct, sys
kit = Image.open(sys.argv[1]); parts = []
for size in sorted(kit.info['sizes']):
    r, g, b, a = kit.ico.getimage(size).convert('RGBA').split()
    out = io.BytesIO(); Image.merge('RGBA', [ImageChops.invert(c) for c in (r, g, b)] + [a]).save(out, 'PNG')
    parts.append((size[0], out.getvalue()))
off = 6 + 16 * len(parts); head = struct.pack('<HHH', 0, 1, len(parts))
for n, png in parts:
    head += struct.pack('<BBBBHHII', n % 256, n % 256, 0, 0, 1, 32, len(png), off); off += len(png)
open('rbx.ico', 'wb').write(head + b''.join(png for _, png in parts))
