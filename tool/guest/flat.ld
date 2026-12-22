SECTIONS {
  . = 0;
  .text : { *(.text.kinship_new) *(.text .text.*) *(.rodata .rodata.*) }
  /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
  .data : { *(.data .data.* .bss .bss.* COMMON) }
}
ASSERT(SIZEOF(.data) == 0, "the new code has data that changes")
