/* LVGL settings for the dial sketch. LVGL reads this file from beside its own folder, so the
 * build copies it next to lvgl in the libraries folder. Every setting not named here keeps the
 * value lv_conf_internal.h gives it. */
#ifndef LV_CONF_H
#define LV_CONF_H

#define LV_COLOR_DEPTH 16
#define LV_USE_STDLIB_MALLOC LV_STDLIB_BUILTIN
#define LV_USE_STDLIB_STRING LV_STDLIB_BUILTIN
#define LV_USE_STDLIB_SPRINTF LV_STDLIB_BUILTIN
#define LV_MEM_SIZE (64U * 1024U)
#define LV_USE_OS LV_OS_NONE
#define LV_USE_LOG 0
#define LV_DRAW_SW_ASM LV_DRAW_SW_ASM_NONE
#define LV_FONT_MONTSERRAT_14 1
#define LV_FONT_MONTSERRAT_28 1
#define LV_FONT_MONTSERRAT_48 1
#define LV_THEME_DEFAULT_TRANSITION_TIME 0

#endif
