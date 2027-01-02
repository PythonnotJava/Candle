---
name: strip
description: "Test a 60-pixel WS2812B strip with single-pixel, low-level RGB pulses and a moving dot on GPIO8. Use only after verifying the data pin and power."
metadata:
  format: "1"
  package: strip
  sdk: ">=0.1.3"
  version: "0.1.0"
  target: [embedded]
  dependencies:
    device_tools: "../device_tools"
  embedded:
    peripherals: [uart, rmt, clock]
  mcp:
    entry: main.candle
    transport: stdio
---

# Strip diagnostics

Check the wiring and independent power budget first. Verify the output pin in
`main.candle`. No output is sent on boot. Use `status` to read the board, then
`pulse` for one LED or `chase` for a moving dot, and `blackout` to clear the frame.
A successful call confirms transmission only. Ask the observer to confirm the
actual lights. Avoid repeated calls if the controller resets or output is erratic.
