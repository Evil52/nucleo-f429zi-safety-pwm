# Hardware Register Verification Script for STM32 NUCLEO-F429ZI (ST-LINK GDB / OpenOCD)
# Verifies SafeOff post-boot state, MPU, Option Bytes, SWD, and PWM timebase readiness.

set pagination off
set confirm off
set language c

echo \n=== [1/7] STM32F429 Chip Identity (DBGMCU_IDCODE @ 0xE0042000) ===\n
set $idcode = *(unsigned int*)0xE0042000
set $dev_id = $idcode & 0xFFF
printf "DBGMCU_IDCODE = 0x%08X (DEV_ID = 0x%03X, expected 0x419 = STM32F429/439)\n", $idcode, $dev_id
if $dev_id != 0x419
  printf "FAIL: Wrong MCU detected (expected 0x419)!\n"
  quit 1
end

echo \n=== [2/7] Anti-Brick Check: Flash Option Bytes RDP (FLASH_OPTCR @ 0x40023C14) ===\n
set $optcr = *(unsigned int*)0x40023C14
set $rdp = ($optcr >> 8) & 0xFF
printf "FLASH_OPTCR   = 0x%08X (RDP = 0x%02X, 0xAA=Level0, 0xCC=Level2-LOCKED)\n", $optcr, $rdp
if $rdp == 0xCC
  printf "FAIL: RDP Level 2 detected!\n"
  quit 1
end

echo \n=== [3/7] Anti-Brick Check: SWD Pins PA13/PA14 Intact (GPIOA_MODER @ 0x40020000) ===\n
set $gpioa_moder = *(unsigned int*)0x40020000
set $pa13_mode = ($gpioa_moder >> 26) & 0x3
set $pa14_mode = ($gpioa_moder >> 28) & 0x3
printf "GPIOA_MODER   = 0x%08X (PA13=%d, PA14=%d, expected 2=AF)\n", $gpioa_moder, $pa13_mode, $pa14_mode
if $pa13_mode != 2 || $pa14_mode != 2
  printf "FAIL: SWD pins PA13/PA14 reconfigured!\n"
  quit 1
end

echo \n=== [4/7] Cortex-M4 MPU & MemManage Enabled (MPU_CTRL @ 0xE000ED94) ===\n
set $mpu_ctrl = *(unsigned int*)0xE000ED94
set $shcsr = *(unsigned int*)0xE000ED24
printf "MPU_CTRL      = 0x%08X (ENABLE=%d), SHCSR = 0x%08X (MEMFAULTENA=%d)\n", $mpu_ctrl, ($mpu_ctrl & 1), $shcsr, (($shcsr >> 16) & 1)
if ($mpu_ctrl & 1) != 1 || (($shcsr >> 16) & 1) != 1
  printf "FAIL: MPU or MemManage fault handler is NOT enabled!\n"
  quit 1
end

echo \n=== [5/7] Cortex-M4 Fault Registers Clean (CFSR @ 0xE000ED28, HFSR @ 0xE000ED2C) ===\n
set $cfsr = *(unsigned int*)0xE000ED28
set $hfsr = *(unsigned int*)0xE000ED2C
printf "SCB_CFSR      = 0x%08X, SCB_HFSR = 0x%08X (expected 0x00000000)\n", $cfsr, $hfsr
if $cfsr != 0 || $hfsr != 0
  printf "FAIL: Active CPU fault flags detected!\n"
  quit 1
end

echo \n=== [6/7] SafeOff Physical Pin Override (PB0=OUT LOW, PB7=OUT LOW, PB14=OUT) ===\n
set $gpiob_moder = *(unsigned int*)0x40020400
set $gpiob_idr = *(unsigned int*)0x40020410
set $pb0_low = ($gpiob_idr & 1) == 0
set $pb7_low = (($gpiob_idr >> 7) & 1) == 0
printf "GPIOB_MODER   = 0x%08X, GPIOB_IDR = 0x%08X (PB0_LOW=%d, PB7_LOW=%d)\n", $gpiob_moder, $gpiob_idr, $pb0_low, $pb7_low
if (($gpiob_moder & 0x3) != 1) || ((($gpiob_moder >> 14) & 0x3) != 1) || ((($gpiob_moder >> 28) & 0x3) != 1)
  printf "FAIL: GPIOB pin modes in SafeOff must be GPIO Output (0b01) on PB0, PB7, PB14!\n"
  quit 1
end
if !$pb0_low || !$pb7_low
  printf "FAIL: Physical pads PB0/PB7 are NOT held LOW in SafeOff!\n"
  quit 1
end

echo \n=== [7/7] PWM Timers Disconnected & Zeroed in SafeOff (TIM3 & TIM4) ===\n
set $tim3_ccer = *(unsigned int*)0x40000420
set $tim3_arr = *(unsigned int*)0x4000042C
set $tim3_ccr3 = *(unsigned int*)0x4000043C
set $tim4_ccer = *(unsigned int*)0x40000820
set $tim4_arr = *(unsigned int*)0x4000082C
set $tim4_ccr2 = *(unsigned int*)0x40000838
printf "TIM3: CCER=0x%X ARR=%u CCR3=%u | TIM4: CCER=0x%X ARR=%u CCR2=%u\n", $tim3_ccer, $tim3_arr, $tim3_ccr3, $tim4_ccer, $tim4_arr, $tim4_ccr2
if $tim3_ccer != 0 || $tim3_arr != 999 || $tim3_ccr3 != 0
  printf "FAIL: TIM3 not safely zeroed/disconnected in SafeOff!\n"
  quit 1
end
if $tim4_ccer != 0 || $tim4_arr != 999 || $tim4_ccr2 != 0
  printf "FAIL: TIM4 not safely zeroed/disconnected in SafeOff!\n"
  quit 1
end

echo \n=== [HARDWARE VERIFY PASS] SafeOff boot & all STM32F429ZI safety registers verified! ===\n
quit 0
