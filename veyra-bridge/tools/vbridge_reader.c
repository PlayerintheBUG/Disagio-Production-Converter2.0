/*
 * vbridge_reader - consume the Veyra Bridge shared-memory ring and stream
 * raw video frames to stdout for ffmpeg.
 *
 *   BGRA8 (fourcc 1) / RGBA8 (2): passthrough  -> ffmpeg -pixel_format bgra|rgba
 *   A2R10G10B10 (4): passthrough               -> ffmpeg -pixel_format x2rgb10le
 *   RGBA16F scRGB (3): converted to P010 (BT.2020, PQ OETF, limited range,
 *     non-constant luminance matrix applied on PQ-encoded RGB, chroma averaged
 *     in the PQ domain) -> ffmpeg -pixel_format p010le
 *
 * MIT licence.
 */
#define _GNU_SOURCE
#include <math.h>
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#define VB_MAGIC 0x47524256u
#define VB_HEADER_SIZE 4096u
#define VB_SLOT_META 64u

enum { VB_FCC_BGRA8 = 1, VB_FCC_RGBA8 = 2, VB_FCC_RGBA16F = 3, VB_FCC_A2R10G10B10 = 4 };

struct VbHeader {
    uint32_t magic, version, width, height, fourcc, stride;
    uint64_t frame_size;
    uint32_t slots, reserved;
    atomic_uint_fast64_t write_seq;
    atomic_uint_fast64_t dropped;
};

static uint8_t *g_shm;
static struct VbHeader *g_hdr;
static uint8_t *g_data_base;

static uint64_t slot_seq(uint32_t slot) {
    uint64_t v;
    __atomic_load((uint64_t *)(g_shm + VB_HEADER_SIZE + (size_t)slot * VB_SLOT_META), &v, __ATOMIC_ACQUIRE);
    return v;
}

static void wait_for(uint64_t seq) {
    for (;;) {
        uint64_t latest = atomic_load(&g_hdr->write_seq);
        if (slot_seq((uint32_t)(seq % g_hdr->slots)) >= seq) return;
        if (latest && latest + g_hdr->slots <= seq) return; /* writer lapped us; reader resyncs in main */
        usleep(200);
    }
}

/* --------------------------------------------------------- fp16 -> P010 -- */

#define LUT_BITS 12
#define LUT_SIZE (1 << LUT_BITS)
static uint16_t g_pq_lut[LUT_SIZE + 1]; /* linear [0..1] -> 10-bit PQ code */

static double pq_oetf(double x) {
    /* SMPTE ST 2084 inverse EOTF, input normalised so 1.0 == 10000 nits */
    const double m1 = 2610.0 / 16384.0, m2 = 2523.0 / 4096.0 * 128.0;
    const double c1 = 3424.0 / 4096.0, c2 = 2413.0 / 4096.0 * 32.0, c3 = 2392.0 / 4096.0 * 32.0;
    if (x <= 0) return 0;
    double xp = pow(x, m1);
    return pow((c1 + c2 * xp) / (1.0 + c3 * xp), m2);
}

static void build_lut(void) {
    for (int i = 0; i <= LUT_SIZE; i++) {
        int code = (int)(pq_oetf((double)i / LUT_SIZE) * 1023.0 + 0.5);
        if (code > 1023) code = 1023;
        g_pq_lut[i] = (uint16_t)code;
    }
}

static inline uint16_t pq_lut(double l) {
    if (l < 0) l = 0;
    if (l > 1.0) l = 1.0;
    int idx = (int)(l * LUT_SIZE + 0.5);
    if (idx > LUT_SIZE) idx = LUT_SIZE;
    return g_pq_lut[idx];
}

static inline float half_to_float(uint16_t h) {
    union { float f; uint32_t u; } u;
    uint32_t sign = (h & 0x8000u) << 16;
    uint32_t exp = (h >> 10) & 0x1fu;
    uint32_t man = h & 0x3ffu;
    if (exp == 0) {
        if (man == 0) { u.u = sign; return u.f; }
        int e = -1;
        while (!(man & 0x400u)) { man <<= 1; e--; }
        man &= 0x3ffu;
        u.u = sign | ((uint32_t)(127 - 15 + e) << 23) | (man << 13);
        return u.f;
    }
    if (exp == 31) { u.u = sign | 0x7f800000u | (man << 13); return u.f; }
    u.u = sign | ((exp - 15 + 127) << 23) | (man << 13);
    return u.f;
}

/* scRGB linear (1.0 == 80 nits) -> 10k-nit-normalised linear, clamp negatives */
static inline double scr_to_linear(double v) { return v > 0 ? v * (80.0 / 10000.0) : 0; }

struct ConvertJob {
    uint32_t start_row, end_row;
    uint32_t w, h;
    const uint16_t *src;
    uint16_t *y, *cb, *cr;
};

static void *convert_rows(void *arg) {
    struct ConvertJob *j = arg;
    for (uint32_t y = j->start_row; y < j->end_row; y++) {
        const uint16_t *row = j->src + (size_t)y * j->w * 4;
        const uint16_t *row2 = (y + 1 < j->h) ? row + (size_t)j->w * 4 : row;
        uint16_t *yrow = j->y + (size_t)y * j->w;
        int chroma_row = (y % 2) == 0;
        uint16_t *crow = NULL;
        if (chroma_row) crow = j->cb + (size_t)(y / 2) * (j->w / 2);
        uint16_t *rrow = NULL;
        if (chroma_row) rrow = j->cr + (size_t)(y / 2) * (j->w / 2);
        for (uint32_t x = 0; x < j->w; x++) {
            double r0 = scr_to_linear(half_to_float(row[x * 4 + 0]));
            double g0 = scr_to_linear(half_to_float(row[x * 4 + 1]));
            double b0 = scr_to_linear(half_to_float(row[x * 4 + 2]));
            uint16_t R = pq_lut(r0), G = pq_lut(g0), B = pq_lut(b0);
            double yl = 0.2627 * R + 0.6780 * G + 0.0593 * B;
            int yv = 64 + (int)(yl * 876.0 / 1023.0 + 0.5);
            if (yv < 64) yv = 64;
            if (yv > 940) yv = 940;
            yrow[x] = (uint16_t)(yv << 6);
            if (chroma_row && (x % 2) == 0) {
                uint32_t x1 = (x + 1 < j->w) ? x + 1 : x;
                uint16_t Rp = pq_lut(scr_to_linear(half_to_float(row2[x1 * 4 + 0])));
                uint16_t Gp = pq_lut(scr_to_linear(half_to_float(row2[x1 * 4 + 1])));
                uint16_t Bp = pq_lut(scr_to_linear(half_to_float(row2[x1 * 4 + 2])));
                /* second pixel of the pair on this row */
                uint32_t x2 = x1;
                uint16_t R2 = R, G2 = G, B2 = B;
                if (x1 != x) { R2 = pq_lut(scr_to_linear(half_to_float(row[x2 * 4 + 0])));
                               G2 = pq_lut(scr_to_linear(half_to_float(row[x2 * 4 + 1])));
                               B2 = pq_lut(scr_to_linear(half_to_float(row[x2 * 4 + 2]))); }
                uint16_t R3 = Rp, G3 = Gp, B3 = Bp;
                if (row2 != row) {
                    R3 = pq_lut(scr_to_linear(half_to_float(row2[x * 4 + 0])));
                    G3 = pq_lut(scr_to_linear(half_to_float(row2[x * 4 + 1])));
                    B3 = pq_lut(scr_to_linear(half_to_float(row2[x * 4 + 2])));
                }
                double cb_sum = 0, cr_sum = 0;
                const uint16_t cs[4][3] = {{R, G, B}, {R2, G2, B2}, {R3, G3, B3}, {Rp, Gp, Bp}};
                for (int k = 0; k < 4; k++) {
                    double yy = 0.2627 * cs[k][0] + 0.6780 * cs[k][1] + 0.0593 * cs[k][2];
                    cb_sum += (cs[k][2] - yy) / 1.8814;
                    cr_sum += (cs[k][0] - yy) / 1.4746;
                }
                int cbi = 512 + (int)(cb_sum / 4.0 * 896.0 + 0.5);
                int cri = 512 + (int)(cr_sum / 4.0 * 896.0 + 0.5);
                if (cbi < 64) cbi = 64;
                if (cbi > 960) cbi = 960;
                if (cri < 64) cri = 64;
                if (cri > 960) cri = 960;
                crow[x / 2] = (uint16_t)(cbi << 6);
                rrow[x / 2] = (uint16_t)(cri << 6);
            }
        }
    }
    return NULL;
}

static void convert_frame_p010(const uint16_t *src, uint16_t *y, uint16_t *cb, uint16_t *cr, uint32_t w, uint32_t h) {
    int nthreads = 4;
    const char *t = getenv("VBRIDGE_THREADS");
    if (t) nthreads = atoi(t);
    if (nthreads < 1) nthreads = 1;
    if (nthreads > 16) nthreads = 16;
    pthread_t th[16];
    struct ConvertJob jobs[16];
    uint32_t chunk = (h + nthreads - 1) / nthreads;
    for (int i = 0; i < nthreads; i++) {
        jobs[i].start_row = i * chunk;
        jobs[i].end_row = ((i + 1) * chunk < h) ? (i + 1) * chunk : h;
        jobs[i].w = w; jobs[i].h = h; jobs[i].src = src;
        jobs[i].y = y; jobs[i].cb = cb; jobs[i].cr = cr;
        if (jobs[i].start_row < jobs[i].end_row) pthread_create(&th[i], NULL, convert_rows, &jobs[i]);
    }
    for (int i = 0; i < nthreads; i++)
        if (jobs[i].start_row < jobs[i].end_row) pthread_join(th[i], NULL);
}

int main(int argc, char **argv) {
    const char *shm_name = "/veyra-bridge";
    const char *out_path = NULL;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--shm") && i + 1 < argc) shm_name = argv[++i];
        else if (!strcmp(argv[i], "--out") && i + 1 < argc) out_path = argv[++i];
        else if (!strcmp(argv[i], "--help")) { fprintf(stderr, "usage: vbridge_reader [--shm /name] [--out FILE|FIFO] > ffmpeg\n"); return 0; }
    }
    int fd = shm_open(shm_name, O_RDONLY, 0);
    if (fd < 0) { fprintf(stderr, "vbridge_reader: cannot open shm %s: %s\n", shm_name, strerror(errno)); return 1; }
    struct stat st;
    fstat(fd, &st);
    g_shm = mmap(NULL, st.st_size, PROT_READ, MAP_SHARED, fd, 0);
    if (g_shm == MAP_FAILED) { fprintf(stderr, "vbridge_reader: mmap failed\n"); return 1; }
    g_hdr = (struct VbHeader *)g_shm;
    for (int i = 0; i < 2000 && g_hdr->magic != VB_MAGIC; i++) usleep(1000);
    if (g_hdr->magic != VB_MAGIC) { fprintf(stderr, "vbridge_reader: bad magic\n"); return 1; }
    g_data_base = g_shm + VB_HEADER_SIZE + (size_t)g_hdr->slots * VB_SLOT_META;
    fprintf(stderr, "vbridge_reader: %ux%u fourcc=%u frame=%llu slots=%u\n", g_hdr->width, g_hdr->height,
            g_hdr->fourcc, (unsigned long long)g_hdr->frame_size, g_hdr->slots);

    FILE *out = stdout;
    if (out_path) {
        /* FIFO: wait (non-blocking retries) until the consumer opens the read end. */
        int ofd = -1;
        for (int i = 0; i < 60000; i++) {
            ofd = open(out_path, O_WRONLY | O_NONBLOCK);
            if (ofd >= 0) break;
            if (errno != ENXIO && errno != ENOENT) {
                fprintf(stderr, "vbridge_reader: cannot open output %s: %s\n", out_path, strerror(errno));
                return 1;
            }
            usleep(10000);
        }
        if (ofd < 0) { fprintf(stderr, "vbridge_reader: no reader on %s\n", out_path); return 1; }
        out = fdopen(ofd, "wb");
        if (!out) { fprintf(stderr, "vbridge_reader: fdopen failed\n"); return 1; }
    }

    uint32_t w = g_hdr->width, h = g_hdr->height;
    uint16_t *ybuf = NULL, *cbbuf = NULL, *crbuf = NULL;
    if (g_hdr->fourcc == VB_FCC_RGBA16F) {
        build_lut();
        ybuf = malloc((size_t)w * h * 2);
        cbbuf = malloc((size_t)(w / 2) * (h / 2) * 2);
        crbuf = malloc((size_t)(w / 2) * (h / 2) * 2);
    }

    uint64_t next = 1;
    for (;;) {
        wait_for(next);
        uint64_t latest = atomic_load(&g_hdr->write_seq);
        if (latest && latest + g_hdr->slots <= next) next = latest; /* lapped: jump to newest */
        uint32_t slot = (uint32_t)(next % g_hdr->slots);
        void *src = g_data_base + (size_t)slot * g_hdr->frame_size;
        switch (g_hdr->fourcc) {
        case VB_FCC_BGRA8:
        case VB_FCC_RGBA8:
        case VB_FCC_A2R10G10B10:
            fwrite(src, 1, g_hdr->frame_size, out);
            break;
        case VB_FCC_RGBA16F:
            convert_frame_p010((const uint16_t *)src, ybuf, cbbuf, crbuf, w, h);
            fwrite(ybuf, 1, (size_t)w * h * 2, out);
            fwrite(cbbuf, 1, (size_t)(w / 2) * (h / 2) * 2, out);
            fwrite(crbuf, 1, (size_t)(w / 2) * (h / 2) * 2, out);
            break;
        default:
            fprintf(stderr, "vbridge_reader: unsupported fourcc %u\n", g_hdr->fourcc);
            return 1;
        }
        if (fflush(out) != 0 || ferror(out)) break;
        next++;
    }
    return 0;
}
