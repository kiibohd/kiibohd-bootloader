MEMORY
{
  /* SRAM addresses for use with SWD. The build script sets the diagnostic size limit. */
  FLASH (rx) : ORIGIN = 0x20000000, LENGTH = __kira_diagnostic_size
  RAM (rwx) : ORIGIN = 0x20010000, LENGTH = 64K
}
