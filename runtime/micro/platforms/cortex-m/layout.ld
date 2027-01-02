ENTRY(reset)
MEMORY {
  FLASH(rx)  : ORIGIN = @FLASH_BASE@, LENGTH = @FLASH@
  SRAM(rwx)  : ORIGIN = @RAM_BASE@, LENGTH = @RAM@
}
_stack = ORIGIN(SRAM) + LENGTH(SRAM);
SECTIONS {
  .vectors : { KEEP(*(.vectors)) } >FLASH
  .text : { *(.text*) *(.rodata*) *(.glue*) . = ALIGN(4); } >FLASH
  .ARM.exidx : { __exidx_start = .; *(.ARM.exidx*) __exidx_end = .; } >FLASH
  .data : { . = ALIGN(4); _sdata = .; *(.data*) . = ALIGN(4); _edata = .; } >SRAM AT>FLASH
  _sidata = LOADADDR(.data);
  .bss (NOLOAD) : { . = ALIGN(8); _sbss = .; *(.bss*) *(COMMON) . = ALIGN(8); _ebss = .; } >SRAM
  ASSERT(_ebss + @STACK@ <= _stack, "SRAM cannot fit globals and reserved stack")
}

