/* Shared serial protocol. A frame is '~', hex-encoded bytes, LF. Byte order
 * is little endian. Decode and validate a full request before calling user
 * code. The same arena is reused for the result after all inputs have been
 * read. */
#include "micro.h"
extern I cm_uart_read(I timeout);
typedef struct {
  W size;
  char utf8[];
} RpcText;
static uint8_t frame[400];
static W pos, limit, nonce;
static bool failed;
static uint16_t crc16(const uint8_t *p, W n) {
  uint16_t crc = 0xffff;
  while (n--) {
    crc ^= (uint16_t)*p++ << 8;
    for (int i = 0; i < 8; i++)
      crc = (uint16_t)((crc << 1) ^ ((crc & 0x8000) ? 0x1021 : 0));
  }
  return crc;
}
static int nibble(int x) {
  if (x >= '0' && x <= '9')
    return x - '0';
  if (x >= 'a' && x <= 'f')
    return x - 'a' + 10;
  if (x >= 'A' && x <= 'F')
    return x - 'A' + 10;
  return -1;
}
static U get(W n) {
  if (failed || n > limit - pos) {
    failed = true;
    return 0;
  }
  U v = 0;
  for (W i = 0; i < n; i++)
    v |= (U)frame[pos++] << (8 * i);
  return v;
}
static void put(U v, W n) {
  if (failed || pos + n > sizeof(frame) - 2) {
    failed = true;
    return;
  }
  for (W i = 0; i < n; i++) {
    frame[pos++] = (uint8_t)v;
    v >>= 8;
  }
}
void cm_rpc_finish(I status) {
  if (failed && status == 0)
    status = 6;
  if (status && status != 4)
    pos = 5;
  W size = pos;
  failed = false;
  pos = 0;
  put(nonce, 4);
  put(status, 1);
  const uint16_t crc = crc16(frame, size);
  frame[size++] = (uint8_t)crc;
  frame[size++] = (uint8_t)(crc >> 8);
  const char *hex = "0123456789abcdef";
  char buf[64];
  output("\n~");
  for (W i = 0; i < size;) {
    W n = 0;
    while (i < size && n < sizeof buf) {
      uint8_t b = frame[i++];
      buf[n++] = hex[b >> 4];
      buf[n++] = hex[b & 15];
    }
    cm_write(buf, n);
  }
  output("\n");
}
I cm_rpc_next(I tag, I wait_ms) {
  // Keep partial packets across ticks. A large request must not starve a
  // periodic control loop while the remaining bytes are still on the wire.
  static W n;
  static int high;
  static bool receiving, bad;
  static U start;
  U deadline = cm_clock() + 1000 * (U)(wait_ms < 1       ? 1
                                       : wait_ms > 60000 ? 60000
                                                         : wait_ms);
  for (;;) {
    U now = cm_clock();
    if (now >= deadline)
      return -1;
    if (receiving && now - start > 500000)
      receiving = false;
    I left = (I)((deadline - now + 999) / 1000);
    I ch = cm_uart_read(receiving && left > 100 ? 100 : left);
    if (ch < 0)
      return -1;
    if (ch == '~') {
      receiving = true;
      bad = false;
      start = cm_clock();
      n = 0;
      high = -1;
      continue;
    }
    if (!receiving)
      return -ch - 2;
    if (ch == '\n') {
      receiving = false;
      break;
    }
    if (ch == '\r')
      continue;
    int x = nibble((int)ch);
    if (x < 0 || n == sizeof frame) {
      bad = true;
      continue;
    }
    if (high < 0)
      high = x;
    else {
      frame[n++] = (uint8_t)((high << 4) | x);
      high = -1;
    }
  }
  if (n < 16 || bad || high >= 0 ||
      crc16(frame, n - 2) != (frame[n - 2] | (frame[n - 1] << 8)))
    return -1;
  pos = 0;
  limit = n - 2;
  failed = false;
  nonce = (W)get(4);
  if (get(8) != (U)tag) {
    cm_rpc_finish(1);
    return -1;
  }
  return (I)get(2);
}
I cm_rpc_get_int(void) { return (I)get(8); }
double cm_rpc_get_double(void) {
  U bits = get(8);
  double v;
  if (((bits >> 52) & 2047) == 2047)
    failed = true;
  memcpy(&v, &bits, 8);
  return v;
}
bool cm_rpc_get_bool(void) {
  U b = get(1);
  if (b > 1)
    failed = true;
  return b == 1;
}
void *cm_rpc_get_String(void) {
  W n = (W)get(2);
  if (n > limit - pos) {
    failed = true;
    n = 0;
  }
  const char *s = (const char *)frame + pos;
  pos += n;
  return candle_rt_string_from_utf8(s, n);
}
I cm_rpc_get_count(void) {
  U n = get(1);
  if (n > 32) {
    failed = true;
    return 0;
  }
  return (I)n;
}
bool cm_rpc_ready(void) {
  bool ok = !failed && pos == limit;
  pos = 5;
  failed = false;
  return ok;
}
void cm_rpc_put_int(I v) { put((U)v, 8); }
void cm_rpc_put_double(double v) {
  U u;
  memcpy(&u, &v, 8);
  put(u, 8);
}
void cm_rpc_put_bool(bool b) { put(b, 1); }
void cm_rpc_put_count(I n) {
  if (n < 0 || n > 32)
    failed = true;
  put((U)n, 1);
}
void cm_rpc_put_String(RpcText *s) {
  if (!s || pos > sizeof(frame) - 4 || s->size > sizeof(frame) - 4 - pos) {
    failed = true;
    return;
  }
  put(s->size, 2);
  if (!failed) {
    memcpy(frame + pos, s->utf8, s->size);
    pos += s->size;
  }
}
