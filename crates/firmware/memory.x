/* STM32F429ZIT6 (NUCLEO-F429ZI) Memory Map
 *
 * Standalone direct-flash layout (2048K Flash, 192K SRAM).
 * For ISO/SAE 21434 Secure Boot production builds with a 64K immutable
 * bootloader at 0x08000000 and 512B signed image header, shift FLASH ORIGIN
 * to 0x08010200 and LENGTH to 1983K (see docs/SAFETY_AND_SECURITY.md).
 */
MEMORY
{
  FLASH : ORIGIN = 0x08000000, LENGTH = 2048K
  RAM   : ORIGIN = 0x20000000, LENGTH = 192K
}
