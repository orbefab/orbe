// Waits for 'g', then verifies octal PSRAM init, heap sizes, an 8 MB write/readback pattern,
// and cycle counts for sequential and random read/write loops in PSRAM vs internal SRAM.
#include <inttypes.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "driver/usb_serial_jtag.h"
#include "esp_cpu.h"
#include "esp_heap_caps.h"
#include "esp_psram.h"
#include "esp32s3/rom/cache.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "soc/extmem_reg.h"
#include "soc/spi_mem_reg.h"

#define BENCH_SEQ_WORDS 16384u  // 64 KB (2x 32 KB DCache)
#define BENCH_HIT_WORDS 4096u   // 16 KB (fits in 32 KB DCache)
#define BENCH_RAND_STEPS 4096u  // random reads across 256 KB (8x 32 KB DCache)
#define BENCH_RAND_WORDS 65536u // 256 KB
#define SRAM_BUF_WORDS 4096u    // 16 KB in internal SRAM

static uint32_t sram_buf[SRAM_BUF_WORDS];

static void write_all(const char *text)
{
    size_t left = strlen(text);
    while (left > 0) {
        int wrote = usb_serial_jtag_write_bytes(text, left, portMAX_DELAY);
        if (wrote <= 0) {
            return;
        }
        text += wrote;
        left -= (size_t)wrote;
    }
}

static void print_line(const char *fmt, ...)
{
    char line[160];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    write_all(line);
}

static uint32_t mask_all(void)
{
    uint32_t old;
    asm volatile("rsil %0, 15" : "=a"(old));
    return old;
}

static void restore_ps(uint32_t old)
{
    asm volatile("wsr %0, PS; rsync" :: "a"(old));
}

static inline uint32_t pattern_word(uint32_t idx)
{
    return (idx * 2654435761u) ^ 0xA55A5AA5u;
}

static uint32_t __attribute__((noinline)) bench_seq_read(const volatile uint32_t *buf, uint32_t words, uint32_t *out_sum)
{
    uint32_t sum = 0;
    uint32_t old = mask_all();
    uint32_t t0 = esp_cpu_get_cycle_count();
    for (uint32_t i = 0; i < words; i++) {
        sum ^= buf[i];
    }
    uint32_t t1 = esp_cpu_get_cycle_count();
    restore_ps(old);
    *out_sum = sum;
    return t1 - t0;
}

static uint32_t __attribute__((noinline)) bench_seq_write(volatile uint32_t *buf, uint32_t words)
{
    uint32_t old = mask_all();
    uint32_t t0 = esp_cpu_get_cycle_count();
    for (uint32_t i = 0; i < words; i++) {
        buf[i] = i ^ 0x5A5A5A5Au;
    }
    uint32_t t1 = esp_cpu_get_cycle_count();
    restore_ps(old);
    return t1 - t0;
}

static uint32_t __attribute__((noinline)) bench_rand_read(const volatile uint32_t *buf, uint32_t mask, uint32_t steps, uint32_t *out_sum)
{
    uint32_t sum = 0;
    uint32_t state = 0x12345678u;
    uint32_t old = mask_all();
    uint32_t t0 = esp_cpu_get_cycle_count();
    for (uint32_t i = 0; i < steps; i++) {
        state = state * 1664525u + 1013904223u;
        uint32_t idx = (state >> 16) & mask;
        sum ^= buf[idx];
    }
    uint32_t t1 = esp_cpu_get_cycle_count();
    restore_ps(old);
    *out_sum = sum;
    return t1 - t0;
}

void app_main(void)
{
    usb_serial_jtag_driver_config_t cfg = {
        .tx_buffer_size = 512,
        .rx_buffer_size = 256,
    };
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&cfg));

    uint8_t byte = 0;
    while (usb_serial_jtag_read_bytes(&byte, 1, portMAX_DELAY) != 1 || byte != 'g') {
    }

    bool inited = esp_psram_is_initialized();
    size_t psram_size = esp_psram_get_size();
    print_line("init %d size %u\n", inited ? 1 : 0, (unsigned)psram_size);

    size_t spiram_total = heap_caps_get_total_size(MALLOC_CAP_SPIRAM);
    size_t spiram_free = heap_caps_get_free_size(MALLOC_CAP_SPIRAM);
    size_t spiram_largest = heap_caps_get_largest_free_block(MALLOC_CAP_SPIRAM);
    size_t internal_free = heap_caps_get_free_size(MALLOC_CAP_INTERNAL);
    print_line(
        "heap spiram_total %u spiram_free %u spiram_largest %u internal_free %u\n",
        (unsigned)spiram_total,
        (unsigned)spiram_free,
        (unsigned)spiram_largest,
        (unsigned)internal_free);

    // Allocate the largest contiguous PSRAM block (~8 MB) and verify a pattern across every 4 KB
    // page (first and last word of each page) plus a full 16 KB byte/halfword/word check.
    size_t alloc_bytes = spiram_largest & ~4095u;
    uint8_t *big = (uint8_t *)heap_caps_malloc(alloc_bytes, MALLOC_CAP_SPIRAM | MALLOC_CAP_8BIT);
    uint32_t errors = 0;
    uint32_t checked_pages = 0;
    if (!big) {
        errors = 1;
    } else {
        uint32_t pages = (uint32_t)(alloc_bytes / 4096u);
        volatile uint32_t *words = (volatile uint32_t *)big;
        for (uint32_t p = 0; p < pages; p++) {
            uint32_t base = p * 1024u;
            words[base] = pattern_word(base);
            words[base + 1023u] = pattern_word(base + 1023u);
        }
        // Invalidate the region so readback comes through the cache from PSRAM.
        Cache_WriteBack_Addr((uint32_t)big, (uint32_t)alloc_bytes);
        Cache_Invalidate_Addr((uint32_t)big, (uint32_t)alloc_bytes);
        for (uint32_t p = 0; p < pages; p++) {
            uint32_t base = p * 1024u;
            if (words[base] != pattern_word(base)) {
                errors++;
            }
            if (words[base + 1023u] != pattern_word(base + 1023u)) {
                errors++;
            }
            checked_pages++;
        }
        // Byte and halfword read/write verification at the start and near the end of 8 MB.
        size_t offsets[2] = {0, alloc_bytes - 64u};
        for (int k = 0; k < 2; k++) {
            volatile uint8_t *b = big + offsets[k];
            for (uint32_t i = 0; i < 64u; i++) {
                b[i] = (uint8_t)((i * 37u + (uint32_t)k * 13u) ^ 0x5Au);
            }
            for (uint32_t i = 0; i < 64u; i++) {
                uint8_t want = (uint8_t)((i * 37u + (uint32_t)k * 13u) ^ 0x5Au);
                if (b[i] != want) {
                    errors++;
                }
            }
            volatile uint16_t *h = (volatile uint16_t *)(big + offsets[k]);
            for (uint32_t i = 0; i < 32u; i++) {
                h[i] = (uint16_t)((i * 0x1235u) ^ 0xBEEFu);
            }
            for (uint32_t i = 0; i < 32u; i++) {
                uint16_t want = (uint16_t)((i * 0x1235u) ^ 0xBEEFu);
                if (h[i] != want) {
                    errors++;
                }
            }
        }
    }
    print_line("pattern bytes %u pages %u errors %u\n",
               (unsigned)alloc_bytes,
               (unsigned)checked_pages,
               (unsigned)errors);

    // Timing benchmarks: internal SRAM vs PSRAM (cache hit, cold sequential read, cold random
    // read, cold sequential write).
    for (uint32_t i = 0; i < SRAM_BUF_WORDS; i++) {
        sram_buf[i] = pattern_word(i);
    }
    uint32_t sum = 0;
    uint32_t sram_seq_cyc = bench_seq_read(sram_buf, SRAM_BUF_WORDS, &sum);
    uint32_t sram_rand_cyc = bench_rand_read(sram_buf, SRAM_BUF_WORDS - 1u, BENCH_RAND_STEPS, &sum);

    uint32_t psram_hit_cyc = 0;
    uint32_t psram_seq_cyc = 0;
    uint32_t psram_rand_cyc = 0;
    uint32_t psram_wr_cyc = 0;
    if (big && alloc_bytes >= BENCH_RAND_WORDS * sizeof(uint32_t)) {
        volatile uint32_t *pbuf = (volatile uint32_t *)big;
        for (uint32_t i = 0; i < BENCH_RAND_WORDS; i++) {
            pbuf[i] = pattern_word(i);
        }
        // Flush dirty lines, warm 16 KB in DCache, then measure hit loop.
        Cache_WriteBack_Addr((uint32_t)pbuf, BENCH_RAND_WORDS * sizeof(uint32_t));
        Cache_Invalidate_Addr((uint32_t)pbuf, BENCH_RAND_WORDS * sizeof(uint32_t));
        (void)bench_seq_read(pbuf, BENCH_HIT_WORDS, &sum);
        psram_hit_cyc = bench_seq_read(pbuf, BENCH_HIT_WORDS, &sum);

        // Cold sequential 64 KB read (clean misses).
        Cache_Invalidate_Addr((uint32_t)pbuf, BENCH_SEQ_WORDS * sizeof(uint32_t));
        psram_seq_cyc = bench_seq_read(pbuf, BENCH_SEQ_WORDS, &sum);

        // Cold random 4096-step read across 256 KB (clean misses).
        Cache_Invalidate_Addr((uint32_t)pbuf, BENCH_RAND_WORDS * sizeof(uint32_t));
        psram_rand_cyc = bench_rand_read(pbuf, BENCH_RAND_WORDS - 1u, BENCH_RAND_STEPS, &sum);

        // Cold sequential 64 KB write (write-allocate + dirty evictions once >32 KB).
        Cache_Invalidate_Addr((uint32_t)pbuf, BENCH_SEQ_WORDS * sizeof(uint32_t));
        psram_wr_cyc = bench_seq_write(pbuf, BENCH_SEQ_WORDS);
    }

    print_line(
        "timing sram_seq %" PRIu32 " sram_rand %" PRIu32 " psram_hit %" PRIu32
        " psram_seq %" PRIu32 " psram_rand %" PRIu32 " psram_wr %" PRIu32 " sum %" PRIx32 "\n",
        sram_seq_cyc,
        sram_rand_cyc,
        psram_hit_cyc,
        psram_seq_cyc,
        psram_rand_cyc,
        psram_wr_cyc,
        sum);

    print_line(
        "regs dcache %08" PRIx32 " core_clk %08" PRIx32 " sram_clk %08" PRIx32
        " sctrl %08" PRIx32 " smem_ac %08" PRIx32 " smem_cali %08" PRIx32 " smem_ddr %08" PRIx32 "\n",
        REG_READ(EXTMEM_DCACHE_CTRL_REG),
        REG_READ(SPI_MEM_CORE_CLK_SEL_REG(0)),
        REG_READ(SPI_MEM_SRAM_CLK_REG(0)),
        REG_READ(SPI_MEM_CACHE_SCTRL_REG(0)),
        REG_READ(SPI_MEM_SPI_SMEM_AC_REG(0)),
        REG_READ(SPI_MEM_SPI_SMEM_TIMING_CALI_REG(0)),
        REG_READ(SPI_MEM_SPI_SMEM_DDR_REG(0)));

    heap_caps_free(big);
    print_line("PSRAM DONE\n");

    while (1) {
        vTaskDelay(pdMS_TO_TICKS(1000));
    }
}
