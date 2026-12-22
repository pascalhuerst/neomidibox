/* LPC1769 on MBHP_CORE_LPC17 without bootloader: the image owns the whole
 * flash and is written with a debug probe (or the ROM's UART ISP).
 *
 * The boot ROM only starts user code if the eight first vector table words
 * sum up to zero. The checksum word at 0x1C is filled in by `cargo xtask
 * build --standalone`; flash the files it writes, not cargo's raw ELF.
 */
MEMORY
{
  FLASH : ORIGIN = 0x00000000, LENGTH = 512K
  RAM   : ORIGIN = 0x10000000, LENGTH = 32K
  /* Second 32K SRAM bank on the AHB bus; unused so far. */
  AHBRAM : ORIGIN = 0x2007C000, LENGTH = 32K
}
