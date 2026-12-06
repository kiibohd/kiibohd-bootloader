MEMORY
{
  /* SRAM-only probe test. Keep the top of SRAM for the stack. */
  FLASH (rx) : ORIGIN = 0x20000000, LENGTH = 64K
  RAM (rwx) : ORIGIN = 0x20010000, LENGTH = 96K
}
