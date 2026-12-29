// A freestanding Wasm guest. The host receives a linear memory offset, never a native pointer.
static unsigned char pixels[4096];

/// Expose the first byte of the guest's scratch buffer.
unsigned char *pixel_buffer(void) {
    return pixels;
}

/// Invert unsigned grayscale samples in place and return their sum.
int invert(int length) {
    if (length < 0 || (unsigned)length > sizeof pixels) return -1;
    int total = 0;
    for (int i = 0; i < length; ++i) {
        pixels[i] = (unsigned char)(255 - pixels[i]);
        total += pixels[i];
    }
    return total;
}
