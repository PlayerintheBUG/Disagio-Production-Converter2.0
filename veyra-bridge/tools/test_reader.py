#!/usr/bin/env python3
"""Smoke test for vbridge_reader: synthesises two shm streams (BGRA8 and
scRGB RGBA16F), runs the reader, and checks the output bytes."""
import mmap, os, struct, subprocess, sys, time

HEADER, SLOT_META = 4096, 64

def make_stream(name, w, h, fourcc, bpp, frames):
    frame = w * h * bpp
    slots = 4
    total = HEADER + slots * SLOT_META + frame * slots
    fd = os.open(f"/dev/shm/{name}", os.O_CREAT | os.O_RDWR | os.O_TRUNC)
    os.ftruncate(fd, total)
    mm = mmap.mmap(fd, total)
    struct.pack_into("<6I", mm, 0, 0x47524256, 1, w, h, fourcc, w * bpp)
    struct.pack_into("<Q4I", mm, 24, frame, slots, 0, 0, 0)
    data_base = HEADER + slots * SLOT_META
    for i, payload in enumerate(frames, start=1):
        slot = i % slots
        mm[data_base + slot * frame : data_base + (slot + 1) * frame] = payload
        seq_off = HEADER + slot * SLOT_META
        struct.pack_into("<Q", mm, seq_off, i)
        struct.pack_into("<Q", mm, 40, i)  # write_seq
    return mm, frame

def run_reader(name):
    p = subprocess.Popen(["./vbridge_reader", "--shm", name],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        out, err = p.communicate(timeout=5)
    except subprocess.TimeoutExpired:
        p.kill(); out, err = p.communicate()
    return out, err.decode()

fails = 0

# --- BGRA8 8x8: 3 frames, first all blue (B=255,G=0,R=0,A=255) --------------
blue = bytes([255, 0, 0, 255]) * (8 * 8)
green = bytes([0, 255, 0, 255]) * (8 * 8)
make_stream("vbridge-test-bgra", 8, 8, 1, 4, [blue, green, blue])
out, err = run_reader("vbridge-test-bgra")
if len(out) == 3 * 8 * 8 * 4 and out[0:4] == b"\xff\x00\x00\xff" and out[8*8*4:8*8*4+4] == b"\x00\xff\x00\xff":
    print("BGRA8 passthrough: OK")
else:
    fails += 1
    print(f"BGRA8 passthrough: FAIL ({len(out)} bytes, {err!r})")

# --- RGBA16F scRGB 8x8: frame of 1.0 (=80 nits) -----------------------------
import math
def pq(x):  # reference implementation for cross-check
    m1, m2 = 2610/16384, 2523/4096*128
    c1, c2, c3 = 3424/4096, 2413/4096*32, 2392/4096*32
    xp = x ** m1
    return ((c1 + c2*xp) / (1 + c3*xp)) ** m2
linear = 1.0 * 80 / 10000
expect_pq_code = round(pq(linear) * 1023)
expect_y = 64 + round(expect_pq_code * 876 / 1023)
one_fp16 = struct.pack("<e", 1.0)
frame = (one_fp16 * 3 + struct.pack("<e", 1.0)) * (8 * 8)
make_stream("vbridge-test-f16", 8, 8, 3, 8, [frame])
out, err = run_reader("vbridge-test-f16")
y_size, c_size = 8*8*2, 4*4*2
if len(out) == y_size + 2 * c_size:
    y = struct.unpack_from("<H", out, 0)[0] >> 6
    cb = struct.unpack_from("<H", out, y_size)[0] >> 6
    cr = struct.unpack_from("<H", out, y_size + c_size)[0] >> 6
    ok = y == expect_y and abs(cb - 512) <= 1 and abs(cr - 512) <= 1
    print(f"scRGB->P010: {'OK' if ok else 'FAIL'} (Y={y}, expect {expect_y}, Cb={cb}, Cr={cr})")
    if not ok: fails += 1
else:
    fails += 1
    print(f"scRGB->P010: FAIL size {len(out)} ({err!r})")

sys.exit(1 if fails else 0)
