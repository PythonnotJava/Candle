---
name: bare-counter
description: "Allocation-free integer code."
metadata:
  format: "1"
  package: bare_counter
  sdk: ">=0.1.3"
  target: [embedded]
  embedded:
    board: stm32f103c6
    profile: bare
    runtime:
      async: false
      stack: 2048
---

