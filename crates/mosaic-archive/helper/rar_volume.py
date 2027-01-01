"""Recognise an explicit next-volume flag at the end of the last supplied RAR part.

This is only a bounded header preflight, not a RAR codec or integrity test. Unknown,
opaque and legacy variants are left to the packaged decoder. Walk actual block
boundaries (never search for a bit pattern in compressed member data).
"""
import binascii
import os
import struct

MAX_HEADERS = 4096
MAX_HEADER_BYTES = 1 << 20
MAX_PADDING = 64 << 10


def vint(read_byte, limit=10):
    value = 0
    for i in range(limit):
        n = read_byte()
        value |= (n & 127) << (7 * i)
        if n < 128:
            return value
    raise ValueError('unsupported header encoding')


def padding_only(f, size):
    left = size - f.tell()
    return 0 <= left <= MAX_PADDING and not any(f.read(left))


def rar4(f, size):
    remaining = MAX_HEADER_BYTES
    for i in range(MAX_HEADERS):
        base = f.read(7)
        if len(base) != 7: return False
        crc, kind, flags, length = struct.unpack('<HBHH', base)
        if not (7 <= length <= remaining and 0x73 <= kind <= 0x7b): return False
        remaining -= length
        body = f.read(length - 7)
        if len(body) != length - 7 or binascii.crc32(base[2:] + body) & 0xffff != crc: return False
        if i == 0 and (kind != 0x73 or not flags & 1 or flags & 0x80): return False
        if kind == 0x7b: return bool(flags & 1) and padding_only(f, size)
        if kind in (0x74, 0x7a) and flags & 0x100: return False  # large-file variant: defer
        if flags & 0x8000:
            if len(body) < 4: return False
            packed = int.from_bytes(body[:4], 'little')
            if packed > size - f.tell(): return False
            f.seek(packed, os.SEEK_CUR)
    return False


def rar5(f, size):
    remaining = MAX_HEADER_BYTES
    for i in range(MAX_HEADERS):
        stored = f.read(4)
        if len(stored) != 4: return False
        encoded = bytearray()
        def size_byte():
            value = f.read(1)
            if not value: raise ValueError('short header')
            encoded.extend(value)
            return value[0]
        length = vint(size_byte, 4)
        if not 0 < length <= remaining: return False
        remaining -= length
        body = f.read(length)
        if len(body) != length or binascii.crc32(body, binascii.crc32(encoded)) != int.from_bytes(stored,'little'): return False
        it = iter(body)
        take = lambda: vint(it.__next__)
        kind, flags = take(), take()
        if flags & 1: take()  # extra-area size (already part of the header)
        packed = take() if flags & 2 else 0
        if i == 0 and (kind != 1 or not take() & 1): return False
        if kind == 4 or packed > size - f.tell(): return False  # protected header: defer
        if kind == 5: return not packed and bool(take() & 1) and padding_only(f, size)
        f.seek(packed, os.SEEK_CUR)
    return False


def needs_next(path):
    with open(path, 'rb') as f:
        magic = f.read(8)
        size = os.fstat(f.fileno()).st_size
        try:
            if magic == b'Rar!\x1a\x07\x01\x00': return rar5(f, size)
            if magic.startswith(b'Rar!\x1a\x07\x00'):
                f.seek(7)
                return rar4(f, size)
        except (ValueError, StopIteration):
            pass
        return False
