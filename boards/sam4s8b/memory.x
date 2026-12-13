/* The flash-linked build overrides these diagnostic SRAM addresses. */
PROVIDE(__sam4s8b_text_base = 0x20000000);
PROVIDE(__sam4s8b_ram_base = 0x20010000);
PROVIDE(__sam4s8b_ram_size = 64K);
MEMORY
{
  FLASH (rx) : ORIGIN = __sam4s8b_text_base, LENGTH = 16K
  RAM (rwx) : ORIGIN = __sam4s8b_ram_base, LENGTH = __sam4s8b_ram_size
}
