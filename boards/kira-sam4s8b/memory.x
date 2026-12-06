/* The flash-linked build overrides these diagnostic SRAM addresses. */
PROVIDE(__kira_text_base = 0x20000000);
PROVIDE(__kira_ram_base = 0x20010000);
PROVIDE(__kira_ram_size = 64K);
MEMORY
{
  FLASH (rx) : ORIGIN = __kira_text_base, LENGTH = 16K
  RAM (rwx) : ORIGIN = __kira_ram_base, LENGTH = __kira_ram_size
}
