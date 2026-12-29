/* The original, for new code that leaves some calls to it: door.rs aims these jumps when the code gets its place. */
kinship_old = 0x10000000;
SECTIONS {
  . = 0;
  .text : { *(.text.kinship_new) *(.text .text.*) *(.rodata .rodata.*) }
  /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
  .data : { *(.data .data.* .bss .bss.* COMMON) }
}
ASSERT(SIZEOF(.data) == 0, "the new code has data that changes")
