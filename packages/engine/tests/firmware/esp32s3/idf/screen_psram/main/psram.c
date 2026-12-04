/*
 * The screen app with LVGL's draw buffer in PSRAM. Link-time wraps leave screen_main.c as it is:
 * lv_display_set_buffers swaps the app's internal buffer for one of the same size in PSRAM, and
 * esp_lcd_new_panel_io_spi sets psram_dma_direct, so GDMA sends the colours from PSRAM after
 * esp_cache_msync writes them back, rather than the SPI driver copying them to internal RAM.
 */
#include <assert.h>
#include <stdio.h>
#include "esp_heap_caps.h"
#include "esp_lcd_io_spi.h"
#include "esp_memory_utils.h"
#include "lvgl.h"

void __real_lv_display_set_buffers(lv_display_t *disp, void *buf1, void *buf2, uint32_t buf_size,
                                   lv_display_render_mode_t render_mode);
esp_err_t __real_esp_lcd_new_panel_io_spi(esp_lcd_spi_bus_handle_t bus, const esp_lcd_panel_io_spi_config_t *io_config,
                                          esp_lcd_panel_io_handle_t *ret_io);

void __wrap_lv_display_set_buffers(lv_display_t *disp, void *buf1, void *buf2, uint32_t buf_size,
                                   lv_display_render_mode_t render_mode)
{
    assert(buf2 == NULL);
    heap_caps_free(buf1);
    void *buf = heap_caps_aligned_alloc(64, buf_size, MALLOC_CAP_SPIRAM);
    assert(buf && esp_ptr_external_ram(buf));
    printf("LCD INFO draw buffer psram %lu\n", (unsigned long)buf_size);
    __real_lv_display_set_buffers(disp, buf, NULL, buf_size, render_mode);
}

esp_err_t __wrap_esp_lcd_new_panel_io_spi(esp_lcd_spi_bus_handle_t bus, const esp_lcd_panel_io_spi_config_t *io_config,
                                          esp_lcd_panel_io_handle_t *ret_io)
{
    esp_lcd_panel_io_spi_config_t config = *io_config;
    config.flags.psram_dma_direct = 1;
    return __real_esp_lcd_new_panel_io_spi(bus, &config, ret_io);
}
