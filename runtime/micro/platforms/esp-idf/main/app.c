#include "driver/gpio.h"
#include "driver/ledc.h"
#include "driver/uart.h"
#include "esp_heap_caps.h"
#include "esp_rom_sys.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "micro.h"

I cm_free_heap(void) { return heap_caps_get_free_size(MALLOC_CAP_8BIT); }
I cm_heap_floor(void) {
  return heap_caps_get_minimum_free_size(MALLOC_CAP_8BIT);
}
I cm_stack_floor(void) { return uxTaskGetStackHighWaterMark(NULL); }

#include <stdio.h>

void cm_write(const char *data, size_t n) {
  if (uart_is_driver_installed(CONFIG_ESP_CONSOLE_UART_NUM)) {
    uart_write_bytes(CONFIG_ESP_CONSOLE_UART_NUM, data, n);
    return;
  }
  fwrite(data, 1, n, stdout);
  fflush(stdout);
}
U cm_clock(void) { return esp_timer_get_time(); }
void cm_wait(U us) {
  if (!us) {
    taskYIELD();
    return;
  }
  U start = cm_clock();
  for (;;) {
    U elapsed = cm_clock() - start;
    if (elapsed >= us)
      return;
    U left = us - elapsed;
    if (left >= 1000u * portTICK_PERIOD_MS) {
      vTaskDelay(pdMS_TO_TICKS(left > 60000000 ? 60000 : left / 1000));
    } else
      esp_rom_delay_us((uint32_t)left);
  }
}
_Noreturn void cm_halt(void) {
  for (;;)
    vTaskDelay(portMAX_DELAY);
}
I cm_pin_mode(I pin, I mode) {
  if (pin < 0 || pin >= GPIO_NUM_MAX || !GPIO_IS_VALID_GPIO(pin) || mode < 0 ||
      mode > 3)
    return -1;
  if (mode == 1 && !GPIO_IS_VALID_OUTPUT_GPIO(pin))
    return -1;
  gpio_config_t cfg = {.pin_bit_mask = 1ULL << pin,
                       .mode = mode == 1 ? GPIO_MODE_OUTPUT : GPIO_MODE_INPUT,
                       .pull_up_en = mode == 2,
                       .pull_down_en = mode == 3};
  return gpio_config(&cfg);
}
I cm_digital_write(I pin, bool high) {
  if (pin < 0 || pin >= GPIO_NUM_MAX || !GPIO_IS_VALID_OUTPUT_GPIO(pin))
    return -1;
  return gpio_set_level((gpio_num_t)pin, high);
}
I cm_digital_read(I pin) {
  if (pin < 0 || pin >= GPIO_NUM_MAX || !GPIO_IS_VALID_GPIO(pin))
    return -1;
  return gpio_get_level((gpio_num_t)pin);
}
I cm_uart_read(I timeout) {
  uint8_t ch;
  if (timeout < 0 || timeout > 3600000)
    return -1;
  if (!uart_is_driver_installed(CONFIG_ESP_CONSOLE_UART_NUM)) {
    if (uart_driver_install(CONFIG_ESP_CONSOLE_UART_NUM, 1024, 1024, 0, NULL,
                            0))
      return -2;
  }
  return uart_read_bytes(CONFIG_ESP_CONSOLE_UART_NUM, &ch, 1,
                         pdMS_TO_TICKS(timeout)) == 1
             ? ch
             : -1;
}
I cm_pwm(I pin, I hz, I duty, I ch) {
  if (pin < 0 || pin >= GPIO_NUM_MAX || !GPIO_IS_VALID_OUTPUT_GPIO(pin) ||
      hz < 1 || hz > 40000 || duty < 0 || duty > 1023 || ch < 0 ||
      ch >= LEDC_CHANNEL_MAX || ch >= LEDC_TIMER_MAX)
    return -1;
  ledc_timer_config_t t = {.speed_mode = LEDC_LOW_SPEED_MODE,
                           .timer_num = ch,
                           .freq_hz = hz,
                           .duty_resolution = LEDC_TIMER_10_BIT,
                           .clk_cfg = LEDC_AUTO_CLK};
  int err = ledc_timer_config(&t);
  if (err)
    return err;
  ledc_channel_config_t c = {.gpio_num = pin,
                             .channel = ch,
                             .speed_mode = LEDC_LOW_SPEED_MODE,
                             .timer_sel = ch,
                             .duty = duty};
  return ledc_channel_config(&c);
}
void app_main(void) {
  output("Candle Micro ready\n");
  int code = candle_micro_entry();
  output("Candle Micro exit ");
  candle_rt_print_int(code);
}
