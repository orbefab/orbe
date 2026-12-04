idf_component_register(SRCS "../../screen/main/screen_main.c" "../../screen/main/wrap.c" "psram.c"
                       INCLUDE_DIRS "../../screen/main"
                       PRIV_REQUIRES knobconsole esp_lcd esp_driver_spi esp_driver_gpio esp_driver_ledc esp_timer mbedtls esp_psram)
foreach(fn esp_lcd_panel_io_tx_param esp_lcd_panel_io_tx_color esp_lcd_panel_draw_bitmap
           spi_device_queue_trans spi_device_polling_transmit spi_device_transmit
           esp_lcd_new_panel_io_spi lv_display_set_buffers)
    target_link_libraries(${COMPONENT_LIB} INTERFACE "-Wl,--wrap=${fn}")
endforeach()
