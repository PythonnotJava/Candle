---
name: telemetry
description: "Candle Micro local dependency example."
metadata:
  format: "1"
  package: telemetry
  sdk: ">=0.1.3"
  target: [embedded]
  dependencies:
    portable_math: "../packages/portable_math"
  embedded:
    architectures: [arm, riscv32]
    os: [baremetal, freertos]
    peripherals: [uart]
---

