/*
 * Veyra Bridge - Vulkan present layer
 *
 * Intercepts vkQueuePresentKHR inside a Wine/Proton process, copies the
 * presented swapchain image into host-visible memory and publishes it on a
 * POSIX shared-memory ring buffer for an external Linux-side encoder.
 *
 * Injected as an explicit Vulkan layer:
 *   VK_LAYER_PATH=<dir> VK_INSTANCE_LAYERS=VK_LAYER_VBridge_present
 * Activated with VBRIDGE_ENABLE=1, transport at VBRIDGE_SHM=/dev/shm/<name>.
 *
 * Output formats (fourcc in the shm header):
 *   1 = B8G8R8A8  (8-bit SDR, tight rows)
 *   2 = R8G8B8A8  (8-bit SDR)
 *   3 = R16G16B16A16 SFLOAT (scRGB, HDR) - 1.0 == 80 nits, values may exceed 1.0
 *   4 = A2R10G10B10 UNORM PACK32 (HDR10 PQ)
 *
 * MIT licence.
 */
#define _GNU_SOURCE
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include <vulkan/vk_layer.h>

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <unistd.h>

#define VB_MAGIC      0x47524256u /* 'VBRG' little endian */
#define VB_VERSION    1u
#define VB_MAX_IMAGES 8u

enum { VB_FCC_BGRA8 = 1, VB_FCC_RGBA8 = 2, VB_FCC_RGBA16F = 3, VB_FCC_A2R10G10B10 = 4 };

#define VB_SLOT_META (64u)
#define VB_HEADER_SIZE (4096u)

struct VbHeader {
    uint32_t magic;
    uint32_t version;
    uint32_t width;
    uint32_t height;
    uint32_t fourcc;
    uint32_t stride;
    uint64_t frame_size;
    uint32_t slots;
    uint32_t reserved;
    atomic_uint_fast64_t write_seq;
    atomic_uint_fast64_t dropped;
};

struct VbSwapchainState {
    VkSwapchainKHR handle;
    VkImage images[VB_MAX_IMAGES];
    uint32_t image_count;
    uint32_t width, height;
    VkFormat format;
    uint32_t fourcc;
    uint32_t bytes_pp;
    struct VbDevice *owner;
    struct VbSwapchainState *next; /* registro globale g_scs */
};

struct VbDevice {
    VkDevice device;
    VkPhysicalDevice physical;
    PFN_vkGetDeviceProcAddr next_gdpa;
    PFN_vkQueueSubmit next_QueueSubmit;
    PFN_vkWaitForFences next_WaitForFences;
    PFN_vkResetFences next_ResetFences;
    PFN_vkResetCommandBuffer next_ResetCommandBuffer;
    PFN_vkMapMemory next_MapMemory;
    PFN_vkCreateBuffer next_CreateBuffer;
    PFN_vkAllocateMemory next_AllocateMemory;
    PFN_vkBindBufferMemory next_BindBufferMemory;
    PFN_vkGetBufferMemoryRequirements next_GetBufferMemoryRequirements;
    PFN_vkCreateCommandPool next_CreateCommandPool;
    PFN_vkAllocateCommandBuffers next_AllocateCommandBuffers;
    PFN_vkBeginCommandBuffer next_BeginCommandBuffer;
    PFN_vkEndCommandBuffer next_EndCommandBuffer;
    PFN_vkCmdPipelineBarrier next_CmdPipelineBarrier;
    PFN_vkCmdCopyImageToBuffer next_CmdCopyImageToBuffer;
    PFN_vkCreateFence next_CreateFence;
    struct VbSwapchainState *swapchains;
    struct { VkQueue queue; uint32_t family; } queues[64];
    uint32_t queue_count;
    uint32_t capture_family;
    int family_resolved;
    uint32_t staging_family;
    int staging_ready;
    uint64_t staging_bytes;
    VkCommandPool cmd_pool;
    VkCommandBuffer cmd_bufs[2];
    VkBuffer staging[2];
    VkDeviceMemory staging_mem[2];
    void *staging_ptr[2];
    VkFence fences[2];
    uint64_t frame_seq;
    int shm_ok;
    uint8_t *shm;
    size_t shm_size;
    struct VbHeader *hdr;
    struct VbDevice *next;
};

static struct VbDevice *g_devices;
static struct VbSwapchainState *g_scs; /* registro globale: sotto winevulkan gli handle di coda si condividono tra device, il lookup per-device trova il device sbagliato */
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static PFN_vkGetInstanceProcAddr g_next_gipa;
static VkInstance g_instance; /* per lookup di funzioni physical-device tramite la catena */
static int g_verbose = -1;

static void vb_log(const char *fmt, ...) {
    if (g_verbose < 0) g_verbose = getenv("VBRIDGE_VERBOSE") ? 1 : 0;
    if (!g_verbose) return;
    va_list ap;
    va_start(ap, fmt);
    fputs("[vbridge] ", stderr);
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
}

static int vb_enabled(void) { return getenv("VBRIDGE_ENABLE") && strcmp(getenv("VBRIDGE_ENABLE"), "1") == 0; }

static uint32_t vb_fourcc_of(VkFormat fmt, uint32_t *bytes_pp) {
    switch (fmt) {
    case VK_FORMAT_B8G8R8A8_UNORM:
    case VK_FORMAT_B8G8R8A8_SRGB:
        *bytes_pp = 4;
        return VB_FCC_BGRA8;
    case VK_FORMAT_R8G8B8A8_UNORM:
    case VK_FORMAT_R8G8B8A8_SRGB:
        *bytes_pp = 4;
        return VB_FCC_RGBA8;
    case VK_FORMAT_R16G16B16A16_SFLOAT:
        *bytes_pp = 8;
        return VB_FCC_RGBA16F;
    case VK_FORMAT_A2R10G10B10_UNORM_PACK32:
        *bytes_pp = 4;
        return VB_FCC_A2R10G10B10;
    default:
        return 0;
    }
}

static struct VbDevice *vb_find_device(VkDevice dev) {
    for (struct VbDevice *d = g_devices; d; d = d->next)
        if (d->device == dev) return d;
    return NULL;
}

static struct VbSwapchainState *vb_find_swapchain_global(VkSwapchainKHR sc) {
    for (struct VbSwapchainState *s = g_scs; s; s = s->next)
        if (s->handle == sc) return s;
    return NULL;
}

static void vb_set_queue_family(VkDevice dev, VkQueue queue, uint32_t family) {
    struct VbDevice *d = vb_find_device(dev);
    if (!d || d->queue_count >= 64) return;
    for (uint32_t i = 0; i < d->queue_count; i++)
        if (d->queues[i].queue == queue) return;
    d->queues[d->queue_count].queue = queue;
    d->queues[d->queue_count].family = family;
    d->queue_count++;
}

static int vb_queue_family_of(struct VbDevice *d, VkQueue queue, uint32_t *family) {
    for (uint32_t i = 0; i < d->queue_count; i++)
        if (d->queues[i].queue == queue) {
            *family = d->queues[i].family;
            return 1;
        }
    return 0;
}

/* Fallback: first queue family exposing GRAPHICS | TRANSFER. */
static void vb_resolve_fallback_family(struct VbDevice *d) {
    if (d->family_resolved || !d->physical || !g_next_gipa || !g_instance) return;
    d->family_resolved = 1;
    PFN_vkGetPhysicalDeviceQueueFamilyProperties gq = (PFN_vkGetPhysicalDeviceQueueFamilyProperties)g_next_gipa(
        g_instance, "vkGetPhysicalDeviceQueueFamilyProperties");
    if (!gq) return;
    uint32_t n = 0;
    gq(d->physical, &n, NULL);
    VkQueueFamilyProperties *props = calloc(n, sizeof(*props));
    if (!props) return;
    gq(d->physical, &n, props);
    for (uint32_t i = 0; i < n; i++)
        if ((props[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) && (props[i].queueFlags & VK_QUEUE_TRANSFER_BIT)) {
            d->capture_family = i;
            break;
        }
    free(props);
}

static void vb_shm_close(struct VbDevice *d) {
    if (d->shm) {
        munmap(d->shm, d->shm_size);
        d->shm = NULL;
        d->shm_size = 0;
    }
    d->hdr = NULL;
    d->shm_ok = 0;
}

static int vb_shm_open_for(struct VbDevice *d, struct VbSwapchainState *s) {
    const char *name = getenv("VBRIDGE_SHM");
    if (!name) name = "/veyra-bridge";
    size_t frame = (size_t)s->width * s->height * s->bytes_pp;
    if (!frame) return 0;
    uint32_t slots = (uint32_t)((512u << 20) / frame);
    if (slots < 2) slots = 2;
    if (slots > 8) slots = 8;
    size_t meta_off = VB_HEADER_SIZE;
    size_t data_off = meta_off + (size_t)slots * VB_SLOT_META;
    size_t total = data_off + frame * slots;

    shm_unlink(name);
    int fd = shm_open(name, O_CREAT | O_EXCL | O_RDWR, 0666);
    if (fd < 0) {
        vb_log("shm_open(%s) failed: %s", name, strerror(errno));
        return 0;
    }
    if (ftruncate(fd, (off_t)total) != 0) {
        vb_log("ftruncate failed: %s", strerror(errno));
        close(fd);
        return 0;
    }
    uint8_t *mem = mmap(NULL, total, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    close(fd);
    if (mem == MAP_FAILED) {
        vb_log("mmap failed");
        return 0;
    }
    memset(mem, 0, VB_HEADER_SIZE + (size_t)slots * VB_SLOT_META);
    struct VbHeader *h = (struct VbHeader *)mem;
    h->magic = VB_MAGIC;
    h->version = VB_VERSION;
    h->width = s->width;
    h->height = s->height;
    h->fourcc = s->fourcc;
    h->stride = s->width * s->bytes_pp;
    h->frame_size = frame;
    h->slots = slots;
    atomic_init(&h->write_seq, 0);
    atomic_init(&h->dropped, 0);
    d->shm = mem;
    d->shm_size = total;
    d->hdr = h;
    d->shm_ok = 1;
    vb_log("shm ready: %s %ux%u fourcc=%u frame=%.1fMiB slots=%u", name, s->width, s->height, s->fourcc,
           frame / 1048576.0, slots);
    return 1;
}

static int vb_prepare_staging(struct VbDevice *d, uint32_t w, uint32_t h, uint32_t bytes_pp, uint32_t family) {
    if (d->staging_ready)
        return d->staging_bytes >= (uint64_t)w * h * bytes_pp && d->staging_family == family;
    VkResult r;
    VkCommandPoolCreateInfo pci = {VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO};
    pci.queueFamilyIndex = family;
    pci.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT;
    vb_log("staging: CreateCommandPool...");
    r = d->next_CreateCommandPool(d->device, &pci, NULL, &d->cmd_pool);
    if (r != VK_SUCCESS) {
        vb_log("CreateCommandPool failed %d", r);
        return 0;
    }
    VkCommandBufferAllocateInfo cbi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO};
    cbi.commandPool = d->cmd_pool;
    cbi.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    cbi.commandBufferCount = 2;
    r = d->next_AllocateCommandBuffers(d->device, &cbi, d->cmd_bufs);
    if (r != VK_SUCCESS) {
        vb_log("AllocateCommandBuffers failed %d", r);
        return 0;
    }
    d->staging_bytes = (uint64_t)w * h * bytes_pp;
    d->staging_family = family;
    vb_log("staging: GetPhysicalDeviceMemoryProperties...");
    if (!g_next_gipa || !g_instance) {
        vb_log("staging: catena istanza non disponibile");
        return 0;
    }
    PFN_vkGetPhysicalDeviceMemoryProperties gmp = (PFN_vkGetPhysicalDeviceMemoryProperties)g_next_gipa(
        g_instance, "vkGetPhysicalDeviceMemoryProperties");
    VkPhysicalDeviceMemoryProperties mp;
    if (gmp) gmp(d->physical, &mp);
    for (int i = 0; i < 2; i++) {
        vb_log("staging[%d]: CreateBuffer...", i);
        VkBufferCreateInfo bi = {VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO};
        bi.size = d->staging_bytes;
        bi.usage = VK_BUFFER_USAGE_TRANSFER_DST_BIT;
        bi.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
        r = d->next_CreateBuffer(d->device, &bi, NULL, &d->staging[i]);
        if (r != VK_SUCCESS) {
            vb_log("CreateBuffer failed %d", r);
            return 0;
        }
        VkMemoryRequirements mr;
        d->next_GetBufferMemoryRequirements(d->device, d->staging[i], &mr);
        VkMemoryAllocateInfo ai = {VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO};
        ai.allocationSize = mr.size;
        uint32_t type = 0xffffffff;
        if (gmp)
            for (uint32_t t = 0; t < mp.memoryTypeCount && type == 0xffffffff; t++) {
                VkMemoryPropertyFlags want = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_CACHED_BIT;
                if (!(mr.memoryTypeBits & (1u << t))) continue;
                if ((mp.memoryTypes[t].propertyFlags & want) == want ||
                    (mp.memoryTypes[t].propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT))
                    type = t;
            }
        if (type == 0xffffffff) {
            vb_log("no host-visible memory type");
            return 0;
        }
        ai.memoryTypeIndex = type;
        vb_log("staging[%d]: AllocateMemory %zu...", i, (size_t)mr.size);
        r = d->next_AllocateMemory(d->device, &ai, NULL, &d->staging_mem[i]);
        if (r != VK_SUCCESS) {
            vb_log("AllocateMemory failed %d", r);
            return 0;
        }
        PFN_vkBindBufferMemory bind =
            (PFN_vkBindBufferMemory)d->next_gdpa(d->device, "vkBindBufferMemory");
        if (!bind) return 0;
        bind(d->device, d->staging[i], d->staging_mem[i], 0);
        PFN_vkMapMemory map = (PFN_vkMapMemory)d->next_gdpa(d->device, "vkMapMemory");
        if (!map) return 0;
        map(d->device, d->staging_mem[i], 0, VK_WHOLE_SIZE, 0, &d->staging_ptr[i]);
        VkFenceCreateInfo fi = {VK_STRUCTURE_TYPE_FENCE_CREATE_INFO};
        // Segnalata: il primo WaitForFences in vb_copy_frame deve ritornare subito.
        fi.flags = VK_FENCE_CREATE_SIGNALED_BIT;
        r = d->next_CreateFence(d->device, &fi, NULL, &d->fences[i]);
        if (r != VK_SUCCESS) {
            vb_log("CreateFence failed %d", r);
            return 0;
        }
    }
    d->staging_ready = 1;
    vb_log("staging ready: %.1f MiB x2 on family %u", d->staging_bytes / 1048576.0, family);
    return 1;
}

static int vb_copy_frame(struct VbDevice *d, VkQueue queue, VkImage image, uint32_t w, uint32_t h,
                         uint32_t bytes_pp, void *dst) {
    uint32_t family;
    static int logged_unknown_queue;
    if (!vb_queue_family_of(d, queue, &family)) {
        if (!logged_unknown_queue) {
            logged_unknown_queue = 1;
            vb_log("copy: queue %p non registrata, uso family di fallback", (void *)queue);
        }
        vb_resolve_fallback_family(d);
        family = d->capture_family;
    }
    if (d->frame_seq < 3) vb_log("copy: frame %llu family=%u", (unsigned long long)d->frame_seq, family);
    if (!vb_prepare_staging(d, w, h, bytes_pp, family)) return 0;

    static uint32_t rotating;
    uint32_t idx = rotating++ & 1;

    if (d->frame_seq < 3) vb_log("copy: attendo fence idx=%u (primo uso: deve essere segnalata)", idx);
    d->next_WaitForFences(d->device, 1, &d->fences[idx], VK_TRUE, UINT64_MAX);
    d->next_ResetFences(d->device, 1, &d->fences[idx]);
    d->next_ResetCommandBuffer(d->cmd_bufs[idx], 0);

    VkCommandBufferBeginInfo bi = {VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};
    bi.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    if (d->next_BeginCommandBuffer(d->cmd_bufs[idx], &bi) != VK_SUCCESS) return 0;

    VkImageMemoryBarrier b = {VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER};
    b.srcAccessMask = VK_ACCESS_MEMORY_READ_BIT | VK_ACCESS_MEMORY_WRITE_BIT;
    b.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    b.oldLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    b.newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    b.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    b.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    b.image = image;
    b.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    b.subresourceRange.levelCount = 1;
    b.subresourceRange.layerCount = 1;
    d->next_CmdPipelineBarrier(d->cmd_bufs[idx], VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, VK_PIPELINE_STAGE_TRANSFER_BIT, 0, 0,
                               NULL, 0, NULL, 1, &b);

    VkBufferImageCopy region = {0};
    region.imageSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    region.imageSubresource.layerCount = 1;
    region.imageExtent.width = w;
    region.imageExtent.height = h;
    region.imageExtent.depth = 1;
    d->next_CmdCopyImageToBuffer(d->cmd_bufs[idx], image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, d->staging[idx], 1,
                                 &region);

    b.srcAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
    b.dstAccessMask = VK_ACCESS_MEMORY_READ_BIT;
    b.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    b.newLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR;
    d->next_CmdPipelineBarrier(d->cmd_bufs[idx], VK_PIPELINE_STAGE_TRANSFER_BIT, VK_PIPELINE_STAGE_ALL_COMMANDS_BIT, 0, 0,
                               NULL, 0, NULL, 1, &b);

    if (d->next_EndCommandBuffer(d->cmd_bufs[idx]) != VK_SUCCESS) return 0;
    VkSubmitInfo si = {VK_STRUCTURE_TYPE_SUBMIT_INFO};
    si.commandBufferCount = 1;
    si.pCommandBuffers = &d->cmd_bufs[idx];
    if (d->next_QueueSubmit(queue, 1, &si, d->fences[idx]) != VK_SUCCESS) {
        vb_log("QueueSubmit fallito");
        return 0;
    }
    if (d->frame_seq < 3) vb_log("copy: submit ok, attendo fence idx=%u", idx);
    if (d->next_WaitForFences(d->device, 1, &d->fences[idx], VK_TRUE, 250000000ull) != VK_SUCCESS) {
        vb_log("wait fence timeout/gpu hang");
        return 0;
    }
    memcpy(dst, d->staging_ptr[idx], (size_t)w * h * bytes_pp);
    if (d->frame_seq < 3) vb_log("copy: ok");
    return 1;
}

static void vb_publish(struct VbDevice *d, VkQueue queue, struct VbSwapchainState *s, uint32_t image_index) {
    if (s->fourcc == 0) {
        if (d->frame_seq == 0) vb_log("unsupported swapchain format %d, capture skipped", s->format);
        return;
    }
    // La finestra di Veyra si ridimensiona (control-bar, aspect): Veyra ricrea
    // la swapchain. Ricreiamo la shm con la nuova geometria; il reader la
    // rileva (cambio inode) e la sessione riavvia l'encoder.
    if (d->shm_ok && d->hdr &&
        (d->hdr->width != s->width || d->hdr->height != s->height || d->hdr->fourcc != s->fourcc)) {
        vb_log("geometria cambiata %ux%u -> %ux%u: ricreo la shm", d->hdr->width, d->hdr->height, s->width,
               s->height);
        vb_shm_close(d);
        if (d->staging_ready && d->staging_bytes < (uint64_t)s->width * s->height * s->bytes_pp) {
            d->staging_ready = 0; /* la prossima copy rialloca */
        }
    }
    if (!d->shm_ok && !vb_shm_open_for(d, s)) return;
    struct VbHeader *h = d->hdr;
    if (h->width != s->width || h->height != s->height || h->fourcc != s->fourcc) return;
    if (image_index >= s->image_count) return;
    uint64_t seq = h->write_seq + 1;
    uint32_t slot = (uint32_t)(seq % h->slots);
    uint64_t meta_off = VB_HEADER_SIZE + (uint64_t)slot * VB_SLOT_META;
    uint64_t data_off = VB_HEADER_SIZE + (uint64_t)h->slots * VB_SLOT_META + (uint64_t)slot * h->frame_size;
    uint64_t *slot_seq = (uint64_t *)(d->shm + meta_off);
    void *data = d->shm + data_off;
    if (!vb_copy_frame(d, queue, s->images[image_index], s->width, s->height, s->bytes_pp, data)) {
        atomic_fetch_add(&h->dropped, 1);
        if (d->frame_seq == 0 && atomic_load(&h->dropped) == 1)
            vb_log("prima copy fallita (verranno tentate le prossime)");
        return;
    }
    __atomic_store_n(slot_seq, seq, __ATOMIC_RELEASE);
    atomic_store(&h->write_seq, seq);
    d->frame_seq = seq;
}

/* ---------------------------------------------------------------- hooks -- */

static VkResult VKAPI_PTR vb_CreateInstance(const VkInstanceCreateInfo *info, const VkAllocationCallbacks *alloc,
                                            VkInstance *out) {
    VkLayerInstanceCreateInfo *lic = (VkLayerInstanceCreateInfo *)(uintptr_t)info->pNext;
    while (lic && !(lic->sType == VK_STRUCTURE_TYPE_LOADER_INSTANCE_CREATE_INFO &&
                    lic->function == VK_LAYER_LINK_INFO))
        lic = (VkLayerInstanceCreateInfo *)(uintptr_t)lic->pNext;
    if (!lic) return VK_ERROR_INITIALIZATION_FAILED;
    PFN_vkGetInstanceProcAddr next_gipa = lic->u.pLayerInfo->pfnNextGetInstanceProcAddr;
    lic->u.pLayerInfo = (VkLayerInstanceLink *)(uintptr_t)lic->u.pLayerInfo->pNext;
    PFN_vkCreateInstance next_create = (PFN_vkCreateInstance)next_gipa(VK_NULL_HANDLE, "vkCreateInstance");
    VkResult r = next_create(info, alloc, out);
    if (r == VK_SUCCESS) {
        pthread_mutex_lock(&g_lock);
        g_next_gipa = next_gipa;
        g_instance = *out;
        pthread_mutex_unlock(&g_lock);
        vb_log("instance created, chain ok");
    }
    return r;
}

static VkResult VKAPI_PTR vb_CreateDevice(VkPhysicalDevice physical, const VkDeviceCreateInfo *info,
                                          const VkAllocationCallbacks *alloc, VkDevice *out) {
    struct VbDevice *d = calloc(1, sizeof(*d));
    if (!d) return VK_ERROR_OUT_OF_HOST_MEMORY;
    d->physical = physical;

    VkLayerDeviceCreateInfo *ldc = (VkLayerDeviceCreateInfo *)(uintptr_t)info->pNext;
    while (ldc && !(ldc->sType == VK_STRUCTURE_TYPE_LOADER_DEVICE_CREATE_INFO && ldc->function == VK_LAYER_LINK_INFO))
        ldc = (VkLayerDeviceCreateInfo *)(uintptr_t)ldc->pNext;
    if (!ldc) {
        free(d);
        return VK_ERROR_INITIALIZATION_FAILED;
    }
    d->next_gdpa = ldc->u.pLayerInfo->pfnNextGetDeviceProcAddr;
    ldc->u.pLayerInfo = (VkLayerDeviceLink *)(uintptr_t)ldc->u.pLayerInfo->pNext;
    PFN_vkCreateDevice next_create = (PFN_vkCreateDevice)g_next_gipa((VkInstance)(uintptr_t)physical, "vkCreateDevice");
    VkResult r = next_create(physical, info, alloc, out);
    if (r == VK_SUCCESS) {
        d->device = *out;
#define VB_GDPA(fn) d->next_##fn = (PFN_vk##fn)d->next_gdpa(d->device, "vk" #fn)
        VB_GDPA(QueueSubmit);
        VB_GDPA(WaitForFences);
        VB_GDPA(ResetFences);
        VB_GDPA(ResetCommandBuffer);
        VB_GDPA(CreateBuffer);
        VB_GDPA(GetBufferMemoryRequirements);
        VB_GDPA(AllocateMemory);
        VB_GDPA(CreateCommandPool);
        VB_GDPA(AllocateCommandBuffers);
        VB_GDPA(BeginCommandBuffer);
        VB_GDPA(EndCommandBuffer);
        VB_GDPA(CmdPipelineBarrier);
        VB_GDPA(CmdCopyImageToBuffer);
        VB_GDPA(CreateFence);
#undef VB_GDPA
        pthread_mutex_lock(&g_lock);
        d->next = g_devices;
        g_devices = d;
        pthread_mutex_unlock(&g_lock);
        vb_log("device hooked");
    } else {
        free(d);
    }
    return r;
}

static VkResult VKAPI_PTR vb_CreateSwapchainKHR(VkDevice device, const VkSwapchainCreateInfoKHR *info,
                                                const VkAllocationCallbacks *alloc, VkSwapchainKHR *out) {
    struct VbDevice *d = vb_find_device(device);
    PFN_vkCreateSwapchainKHR next = (PFN_vkCreateSwapchainKHR)d->next_gdpa(device, "vkCreateSwapchainKHR");
    VkSwapchainCreateInfoKHR mod = *info;
    if (vb_enabled() && d) {
        if (!(mod.imageUsage & VK_IMAGE_USAGE_TRANSFER_SRC_BIT)) {
            mod.imageUsage |= VK_IMAGE_USAGE_TRANSFER_SRC_BIT;
            vb_log("added TRANSFER_SRC usage to swapchain");
        }
    }
    VkResult r = next(device, &mod, alloc, out);
    if (r == VK_SUCCESS && vb_enabled() && d) {
        uint32_t bpp = 0;
        uint32_t fourcc = vb_fourcc_of(info->imageFormat, &bpp);
        struct VbSwapchainState *s = calloc(1, sizeof(*s));
        s->handle = *out;
        s->width = info->imageExtent.width;
        s->height = info->imageExtent.height;
        s->format = info->imageFormat;
        s->fourcc = fourcc;
        s->bytes_pp = bpp;
        s->owner = d;
        pthread_mutex_lock(&g_lock);
        s->next = g_scs;
        g_scs = s;
        pthread_mutex_unlock(&g_lock);
        vb_log("swapchain %ux%u fmt=%d fourcc=%u", s->width, s->height, s->format, fourcc);
    }
    return r;
}

static VkResult VKAPI_PTR vb_GetSwapchainImagesKHR(VkDevice device, VkSwapchainKHR sc, uint32_t *count,
                                                   VkImage *images) {
    struct VbDevice *d = vb_find_device(device);
    PFN_vkGetSwapchainImagesKHR next = (PFN_vkGetSwapchainImagesKHR)d->next_gdpa(device, "vkGetSwapchainImagesKHR");
    VkResult r = next(device, sc, count, images);
    if (r == VK_SUCCESS && images && d) {
        struct VbSwapchainState *s = vb_find_swapchain_global(sc);
        if (s && *count <= VB_MAX_IMAGES) {
            memcpy(s->images, images, *count * sizeof(VkImage));
            s->image_count = *count;
        }
    }
    return r;
}

static void VKAPI_PTR vb_DestroySwapchainKHR(VkDevice device, VkSwapchainKHR sc, const VkAllocationCallbacks *alloc) {
    pthread_mutex_lock(&g_lock);
    struct VbSwapchainState **pp = &g_scs;
    while (*pp && (*pp)->handle != sc) pp = &(*pp)->next;
    if (*pp) {
        struct VbSwapchainState *dead = *pp;
        *pp = dead->next;
        free(dead);
    }
    pthread_mutex_unlock(&g_lock);
    PFN_vkDestroySwapchainKHR next = (PFN_vkDestroySwapchainKHR)vb_find_device(device)->next_gdpa(device, "vkDestroySwapchainKHR");
    next(device, sc, alloc);
}

static void VKAPI_PTR vb_GetDeviceQueue(VkDevice device, uint32_t family, uint32_t index, VkQueue *queue) {
    PFN_vkGetDeviceQueue next = (PFN_vkGetDeviceQueue)vb_find_device(device)->next_gdpa(device, "vkGetDeviceQueue");
    next(device, family, index, queue);
    if (*queue) {
        vb_log("GetDeviceQueue family=%u index=%u -> %p", family, index, (void *)*queue);
        vb_set_queue_family(device, *queue, family);
    }
}

static void VKAPI_PTR vb_GetDeviceQueue2(VkDevice device, VkDeviceQueueInfo2 *info, VkQueue *queue) {
    PFN_vkGetDeviceQueue2 next = (PFN_vkGetDeviceQueue2)vb_find_device(device)->next_gdpa(device, "vkGetDeviceQueue2");
    next(device, info, queue);
    if (*queue) {
        vb_log("GetDeviceQueue2 family=%u index=%u -> %p", info->queueFamilyIndex, info->queueIndex, (void *)*queue);
        vb_set_queue_family(device, *queue, info->queueFamilyIndex);
    }
}

static VkResult VKAPI_PTR vb_QueuePresentKHR(VkQueue queue, const VkPresentInfoKHR *info) {
    static int logged_present;
    if (!logged_present) {
        logged_present = 1;
        vb_log("QueuePresent hook chiamato (queue=%p)", (void *)queue);
    }
    struct VbDevice *d = NULL;
    for (uint32_t i = 0; i < info->swapchainCount && !d; i++) {
        struct VbSwapchainState *s = vb_find_swapchain_global(info->pSwapchains[i]);
        if (s) d = s->owner;
    }
    if (!d) {
        /* coda di un device senza swapchain tracciate: risaliamo dal handle coda */
        for (struct VbDevice *it = g_devices; it && !d; it = it->next)
            for (uint32_t i = 0; i < it->queue_count; i++)
                if (it->queues[i].queue == queue) { d = it; break; }
    }
    if (!d) d = g_devices;
    if (vb_enabled() && d && info->swapchainCount > 0) {
        for (uint32_t i = 0; i < info->swapchainCount; i++) {
            struct VbSwapchainState *s = vb_find_swapchain_global(info->pSwapchains[i]);
            if (s && s->image_count > 0 && s->fourcc)
                vb_publish(d, queue, s, info->pImageIndices[i]);
        }
    }
    if (!d) return VK_SUCCESS;
    PFN_vkQueuePresentKHR next = (PFN_vkQueuePresentKHR)d->next_gdpa(d->device, "vkQueuePresentKHR");
    return next(queue, info);
}

/* ------------------------------------------------------- chain plumbing -- */

static uint32_t VKAPI_PTR vb_EnumerateInstanceLayerProperties(uint32_t *count, VkLayerProperties *props) {
    (void)props;
    *count = 0;
    return VK_SUCCESS;
}

static uint32_t VKAPI_PTR vb_EnumerateInstanceExtensionProperties(const char *layer, uint32_t *count,
                                                                  VkExtensionProperties *props) {
    (void)layer;
    (void)props;
    *count = 0;
    return VK_SUCCESS;
}

static PFN_vkVoidFunction VKAPI_PTR vb_GetInstanceProcAddr(VkInstance instance, const char *name) {
    if (!strcmp(name, "vkGetInstanceProcAddr")) return (PFN_vkVoidFunction)vb_GetInstanceProcAddr;
    if (!strcmp(name, "vkEnumerateInstanceLayerProperties"))
        return (PFN_vkVoidFunction)vb_EnumerateInstanceLayerProperties;
    if (!strcmp(name, "vkEnumerateInstanceExtensionProperties"))
        return (PFN_vkVoidFunction)vb_EnumerateInstanceExtensionProperties;
    if (!strcmp(name, "vkCreateInstance")) return (PFN_vkVoidFunction)vb_CreateInstance;
    if (!instance) return NULL;
    if (!strcmp(name, "vkCreateDevice")) return (PFN_vkVoidFunction)vb_CreateDevice;
    if (g_next_gipa) return g_next_gipa(instance, name);
    return NULL;
}

static PFN_vkVoidFunction VKAPI_PTR vb_GetDeviceProcAddr(VkDevice device, const char *name) {
    if (!strcmp(name, "vkGetDeviceProcAddr")) return (PFN_vkVoidFunction)vb_GetDeviceProcAddr;
    if (!strcmp(name, "vkQueuePresentKHR")) return (PFN_vkVoidFunction)vb_QueuePresentKHR;
    if (!strcmp(name, "vkCreateSwapchainKHR")) return (PFN_vkVoidFunction)vb_CreateSwapchainKHR;
    if (!strcmp(name, "vkGetSwapchainImagesKHR")) return (PFN_vkVoidFunction)vb_GetSwapchainImagesKHR;
    if (!strcmp(name, "vkDestroySwapchainKHR")) return (PFN_vkVoidFunction)vb_DestroySwapchainKHR;
    if (!strcmp(name, "vkGetDeviceQueue")) return (PFN_vkVoidFunction)vb_GetDeviceQueue;
    if (!strcmp(name, "vkGetDeviceQueue2")) return (PFN_vkVoidFunction)vb_GetDeviceQueue2;
    struct VbDevice *d = vb_find_device(device);
    if (d && d->next_gdpa) return d->next_gdpa(device, name);
    return NULL;
}

__attribute__((visibility("default"))) PFN_vkVoidFunction vkGetInstanceProcAddr(VkInstance instance, const char *name) {
    return vb_GetInstanceProcAddr(instance, name);
}

__attribute__((visibility("default"))) PFN_vkVoidFunction vkGetDeviceProcAddr(VkDevice device, const char *name) {
    return vb_GetDeviceProcAddr(device, name);
}
