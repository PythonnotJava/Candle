#include "driver/gpio.h"
#include "driver/i2c_master.h"
#include "driver/rmt_encoder.h"
#include "driver/rmt_tx.h"
#include "driver/spi_master.h"
#include "esp_adc/adc_oneshot.h"
#include "micro.h"
extern unsigned char *cm_buffer(void *, I, I);
static bool output_pin(I pin) {
  return pin >= 0 && pin < GPIO_NUM_MAX && GPIO_IS_VALID_OUTPUT_GPIO(pin);
}
static bool input_pin(I pin) {
  return pin >= 0 && pin < GPIO_NUM_MAX && GPIO_IS_VALID_GPIO(pin);
}
I cm_adc(I pin) {
  adc_unit_t unit;
  adc_channel_t ch;
  if (!input_pin(pin) || adc_oneshot_io_to_channel(pin, &unit, &ch) != ESP_OK)
    return -1;
  adc_oneshot_unit_init_cfg_t cfg = {.unit_id = unit};
  adc_oneshot_unit_handle_t adc;
  esp_err_t e = adc_oneshot_new_unit(&cfg, &adc);
  if (e)
    return -e;
  adc_oneshot_chan_cfg_t profile = {.atten = ADC_ATTEN_DB_12,
                                    .bitwidth = ADC_BITWIDTH_DEFAULT};
  int raw = 0;
  e = adc_oneshot_config_channel(adc, ch, &profile);
  if (!e)
    e = adc_oneshot_read(adc, ch, &raw);
  adc_oneshot_del_unit(adc);
  return e ? -e : raw;
}
static i2c_master_bus_handle_t i2c;
static W speed;
I cm_i2c_open(I sda, I scl, I hz) {
  if (i2c || !output_pin(sda) || !output_pin(scl) || sda == scl || hz < 10000 ||
      hz > 400000)
    return -1;
  i2c_master_bus_config_t cfg = {.i2c_port = -1,
                                 .sda_io_num = sda,
                                 .scl_io_num = scl,
                                 .clk_source = I2C_CLK_SRC_DEFAULT,
                                 .glitch_ignore_cnt = 7,
                                 .flags.enable_internal_pullup = true};
  speed = hz;
  return i2c_new_master_bus(&cfg, &i2c);
}
I cm_i2c_close(void) {
  if (!i2c)
    return 0;
  esp_err_t e = i2c_del_master_bus(i2c);
  if (!e)
    i2c = NULL;
  return e;
}
I cm_i2c_exchange(I addr, void *src, I off, I n, void *dst, I start, I m,
                  I timeout) {
  if (!i2c || addr < 8 || addr > 119 || timeout <= 0 || timeout > 10000)
    return -1;
  uint8_t *tx = cm_buffer(src, off, n), *rx = cm_buffer(dst, start, m);
  if (!n && !m)
    return i2c_master_probe(i2c, addr, timeout);
  i2c_device_config_t cfg = {.dev_addr_length = I2C_ADDR_BIT_LEN_7,
                             .device_address = addr,
                             .scl_speed_hz = speed};
  i2c_master_dev_handle_t dev;
  esp_err_t e = i2c_master_bus_add_device(i2c, &cfg, &dev);
  if (e)
    return e;
  if (n && m)
    e = i2c_master_transmit_receive(dev, tx, n, rx, m, timeout);
  else if (n)
    e = i2c_master_transmit(dev, tx, n, timeout);
  else
    e = i2c_master_receive(dev, rx, m, timeout);
  esp_err_t release = i2c_master_bus_rm_device(dev);
  return e ? e : release;
}
static spi_device_handle_t spi;
I cm_spi_open(I clk, I mosi, I miso, I cs, I hz, I mode) {
  if (spi || !output_pin(clk) || !output_pin(mosi) || !input_pin(miso) ||
      !output_pin(cs) || mode < 0 || mode > 3 || hz < 10000 || hz > 40000000 ||
      clk == mosi || clk == miso || clk == cs || mosi == miso || mosi == cs ||
      miso == cs)
    return -1;
  spi_bus_config_t pins = {.sclk_io_num = clk,
                           .mosi_io_num = mosi,
                           .miso_io_num = miso,
                           .quadwp_io_num = -1,
                           .quadhd_io_num = -1,
                           .max_transfer_sz = 4092};
  esp_err_t e = spi_bus_initialize(SPI2_HOST, &pins, SPI_DMA_CH_AUTO);
  if (e)
    return e;
  spi_device_interface_config_t cfg = {
      .mode = mode, .clock_speed_hz = hz, .spics_io_num = cs, .queue_size = 1};
  e = spi_bus_add_device(SPI2_HOST, &cfg, &spi);
  if (e)
    spi_bus_free(SPI2_HOST);
  return e;
}
I cm_spi_exchange(void *src, I off, void *dst, I start, I n) {
  if (!spi || n < 1 || n > 4092)
    return -1;
  spi_transaction_t t = {.length = n * 8,
                         .tx_buffer = cm_buffer(src, off, n),
                         .rx_buffer = cm_buffer(dst, start, n)};
  return spi_device_transmit(spi, &t);
}
I cm_spi_close(void) {
  if (!spi)
    return 0;
  esp_err_t e = spi_bus_remove_device(spi);
  if (e)
    return e;
  spi = NULL;
  return spi_bus_free(SPI2_HOST);
}
// Keep a single channel while a strip is active. The Candle scheduler is
// single-threaded. Changing pins or releasing the bus disposes both handles.
static rmt_channel_handle_t out;
static rmt_encoder_handle_t enc;
static I active_pin = -1;
static U last_frame;
I cm_pixel_close(void) {
  if (out && active_pin >= 0)
    rmt_disable(out);
  if (enc)
    rmt_del_encoder(enc);
  if (out)
    rmt_del_channel(out);
  enc = NULL;
  out = NULL;
  active_pin = -1;
  return 0;
}
I cm_pixel_stream(I pin, void *src, I off, I n) {
  if (!output_pin(pin) || n <= 0 || n % 3 || n > 12288)
    return -1;
  unsigned char *frame = cm_buffer(src, off, n);
  rmt_tx_channel_config_t cfg = {.gpio_num = pin,
                                 .clk_src = RMT_CLK_SRC_DEFAULT,
                                 .resolution_hz = 20000000,
                                 .mem_block_symbols = 48,
                                 .trans_queue_depth = 1};
  rmt_bytes_encoder_config_t symbols = {
      .bit0 = {.level0 = 1, .duration0 = 7, .level1 = 0, .duration1 = 18},
      .bit1 = {.level0 = 1, .duration0 = 14, .level1 = 0, .duration1 = 11},
      .flags.msb_first = 1};
  rmt_transmit_config_t options = {.loop_count = 0};
  esp_err_t e = ESP_OK;
  if (active_pin != pin) {
    cm_pixel_close();
    e = rmt_new_tx_channel(&cfg, &out);
    if (!e)
      e = rmt_new_bytes_encoder(&symbols, &enc);
    if (!e)
      e = rmt_enable(out);
    if (!e)
      active_pin = pin;
  }
  if (!e) {
    U elapsed = cm_clock() - last_frame;
    if (elapsed < 320)
      cm_wait(320 - elapsed);
    e = rmt_transmit(out, enc, frame, n, &options);
    if (!e)
      e = rmt_tx_wait_all_done(out, 500);
    last_frame = cm_clock();
  }
  if (e)
    cm_pixel_close();
  return e;
}
