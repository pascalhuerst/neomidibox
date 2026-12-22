/* LPC1769 on MBHP_CORE_LPC17, started by the MIOS32 bootloader.
 *
 * The bootloader owns flash sectors 0..3 (0x0000_0000 .. 0x0000_3FFF) and
 * expects the application's vector table at 0x0000_4000. It must never be
 * overwritten: without it the board can only be recovered with a debug probe.
 */
MEMORY
{
  FLASH : ORIGIN = 0x00004000, LENGTH = 512K - 16K
  RAM   : ORIGIN = 0x10000000, LENGTH = 32K
  /* Second 32K SRAM bank on the AHB bus; unused so far. */
  AHBRAM : ORIGIN = 0x2007C000, LENGTH = 32K
}
