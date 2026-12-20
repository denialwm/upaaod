#!/usr/bin/env python3
"""Decode a PNG with the Python standard library only and write raw little-endian
ARGB8888/XRGB8888 u32 pixels (0xAARRGGBB: bytes [B, G, R, A] in memory).

    png2raw.py IN.png OUT.xrgb

Supports 8-bit RGB, RGBA, grey, grey+alpha and palette images, non-interlaced.
"""

import struct
import sys
import zlib


def decode(path):
    data = open(path, "rb").read()
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        sys.exit(f"{path}: not a PNG")
    pos = 8
    idat = b""
    palette = None
    trns = None
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, ctype, _, _, interlace = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = [tuple(body[i:i + 3]) for i in range(0, len(body), 3)]
        elif kind == b"tRNS":
            trns = body
        elif kind == b"IDAT":
            idat += body
        elif kind == b"IEND":
            break
    if depth != 8 or interlace:
        sys.exit(f"{path}: only 8-bit, non-interlaced PNGs are supported")
    channels = {0: 1, 2: 3, 3: 1, 4: 2, 6: 4}[ctype]

    raw = zlib.decompress(idat)
    stride = width * channels
    rows = []
    prev = bytearray(stride)
    i = 0
    for _ in range(height):
        f = raw[i]
        line = bytearray(raw[i + 1:i + 1 + stride])
        i += 1 + stride
        for x in range(stride):
            a = line[x - channels] if x >= channels else 0
            b = prev[x]
            c = prev[x - channels] if x >= channels else 0
            if f == 1:
                line[x] = (line[x] + a) & 0xFF
            elif f == 2:
                line[x] = (line[x] + b) & 0xFF
            elif f == 3:
                line[x] = (line[x] + ((a + b) >> 1)) & 0xFF
            elif f == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else (b if pb <= pc else c)
                line[x] = (line[x] + pred) & 0xFF
        rows.append(line)
        prev = line

    pixels = []
    for line in rows:
        for x in range(width):
            px = line[x * channels:(x + 1) * channels]
            if ctype == 0:
                r = g = b = px[0]; a = 255
            elif ctype == 2:
                r, g, b = px; a = 255
            elif ctype == 3:
                r, g, b = palette[px[0]]
                a = trns[px[0]] if trns and px[0] < len(trns) else 255
            elif ctype == 4:
                r = g = b = px[0]; a = px[1]
            else:
                r, g, b, a = px
            pixels.append((r, g, b, a))
    return width, height, pixels


def argb32(r, g, b, a=255):
    return (a << 24) | (r << 16) | (g << 8) | b


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    width, height, pixels = decode(sys.argv[1])
    out = bytearray(width * height * 4)
    pos = 0
    for r, g, b, a in pixels:
        out[pos] = b
        out[pos + 1] = g
        out[pos + 2] = r
        out[pos + 3] = a
        pos += 4
    open(sys.argv[2], "wb").write(out)


if __name__ == "__main__":
    main()
