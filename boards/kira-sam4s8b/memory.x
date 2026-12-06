MEMORY
{
  /* SRAM addresses for use with SWD. 16 KiB is the factory flash footprint. */
  FLASH (rx) : ORIGIN = 0x20000000, LENGTH = 16K
  RAM (rwx) : ORIGIN = 0x20010000, LENGTH = 64K
}
