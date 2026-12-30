/* The address of the original function, for new code that passes some calls to it. door.rs redirects these jumps once
   the final location of the code is known. */
kinship_old = 0x10000000;
SECTIONS {
  . = 0;
  .text : { *(.text.kinship_new) *(.text .text.*) *(.rodata .rodata.*) }
  /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
  .data : { *(.data .data.* .bss .bss.* COMMON) }
}
ASSERT(SIZEOF(.data) == 0, "the new code has data that changes")
