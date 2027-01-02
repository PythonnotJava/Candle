---
name: device-tools
description: "Inspect a Candle Micro board over UART, read its uptime and memory counters, and verify typed calls. Use for safe on-device diagnostics without driving any pins."
metadata:
  format: "1"
  package: device_tools
  version: "0.1.0"
  sdk: ">=0.1.3"
  target: [embedded]
  embedded:
    architectures: [arm, riscv32]
    peripherals: [clock, uart]
  mcp:
    entry: main.candle
    transport: stdio
---

# Device tools

Use `candlem check examples/device_tools -b BOARD` to validate this package.
After the operator has installed the firmware, start the local bridge with
`candlem web examples/device_tools -b BOARD -p PORT`. Connect via `candlem mcp`.
Use `status` to inspect the live device. Use `fibonacci` with an index from 0 to 90,
`echo` for UTF-8 and `scale` for small batches of readings.
Never flash a different program or change pin states as part of diagnostics.

Import `device_tools` as a library to reuse the functions in `lib/device_tools.candle`.
Only the wrappers and registrations in the selected entry are exported to MCP.
