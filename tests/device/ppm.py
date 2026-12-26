"""Wandelt PPM in PNG um, nur mit der Standardbibliothek: ppm.py ein.ppm aus.png"""
import struct, sys, zlib

data = open(sys.argv[1], "rb").read()
head, pixels = data.split(b"\n", 1)
w, h = map(int, head.split()[1:3])
rows = b"".join(b"\0" + pixels[y * w * 3:(y + 1) * w * 3] for y in range(h))
chunk = lambda kind, body: struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body))
open(sys.argv[2], "wb").write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b""))
