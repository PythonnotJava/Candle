---
name: flow
description: "Operate a continuous, dim 60-pixel WS2812B chase on GPIO8 and inspect frame timing and memory. Use only with matching wiring and power."
metadata:
  format: "1"
  package: flow
  sdk: ">=0.1.3"
  version: "0.1.0"
  target: [embedded]
  dependencies:
    device_tools: "../device_tools"
  embedded:
    peripherals: [uart, rmt, clock]
    runtime: {pool: 8192, roots: 96, stack: 6144}
  mcp:
    entry: main.candle
    transport: stdio
---


# Running light

This example starts on boot. Match the strip length, power and GPIO before flashing.
Use `metrics` to inspect timing and free memory. Use `flow` to resume and choose
a frame period between 20 and 200 milliseconds. Call `freeze` to hold the
frame or `blackout` to stop and clear it. Avoid updating the pin configuration
while a strip is active. GPIO numbers are defined by the example, not the SDK.
