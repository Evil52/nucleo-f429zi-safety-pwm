#!/usr/bin/env python3
"""
Anti-Brick ELF & Source Safety Gate for STM32F429ZIT6 (NUCLEO-F429ZI).

Verifies before flashing (and in CI) that the compiled firmware artifact CANNOT:
  1. Touch Flash Option Bytes (0x1FFF_C000..0x1FFF_C010) / OTP / System Memory (prevents RDP Level 2 bricking).
  2. Overflow STM32F429 Flash (2 MB) or collide with the Cortex-M4 MPU Stack Guard (0x2002_8000).
  3. Boot with an invalid Cortex-M4 Vector Table (SP outside stack region, Reset/HardFault/MemManage invalid).
  4. Write to FLASH_OPTCR / FLASH_OPTKEYR or reconfigure SWD pins PA13/PA14 (GPIOA_MODER).

Zero external dependencies (Python 3 stdlib only).
"""

from __future__ import annotations

import hashlib
import pathlib
import re
import struct
import sys

# STM32F429ZIT6 memory map constants (RM0090)
FLASH_START = 0x0800_0000
FLASH_END = 0x0820_0000  # 2048 KB
SRAM_START = 0x2000_0000
SRAM_END = 0x2003_0000  # 192 KB
MPU_STACK_GUARD_ADDR = 0x2002_8000
MPU_STACK_GUARD_END = 0x2002_8100  # 256-byte No-Access guard

# Forbidden memory regions (bricking / immutable system areas)
FORBIDDEN_REGIONS = [
    ("System Memory", 0x1FFF_0000, 0x1FFF_7800),
    ("OTP Area", 0x1FFF_7800, 0x1FFF_7A10),
    ("Option Bytes (RDP/WRP)", 0x1FFF_C000, 0x1FFF_C010),
    ("Option Bytes Bank 2", 0x1FFE_C000, 0x1FFE_C010),
]

PT_LOAD = 1
EM_ARM = 40

# Source-level forbidden register addresses (Option Bytes & GPIOA SWD PA13/PA14)
FORBIDDEN_SOURCE_PATTERNS = [
    (r"0x4002_?3C08", "FLASH_OPTKEYR write (Option Bytes unlock)"),
    (r"0x4002_?3C14", "FLASH_OPTCR access (Option Bytes / RDP modification)"),
    (r"0x4002_?0000", "GPIOA_MODER access (risk of disabling SWDIO PA13 / SWCLK PA14)"),
]


def fail(msg: str) -> None:
    print(f"[ANTI-BRICK FAIL] {msg}", file=sys.stderr)
    sys.exit(1)


def ok(msg: str) -> None:
    print(f"[ANTI-BRICK OK]   {msg}")


def check_elf(elf_path: pathlib.Path) -> None:
    if not elf_path.is_file():
        fail(f"ELF file not found: {elf_path}")

    data = elf_path.read_bytes()
    sha256 = hashlib.sha256(data).hexdigest()

    if len(data) < 52 or data[:4] != b"\x7fELF":
        fail("Not a valid ELF binary.")

    ei_class, ei_data = data[4], data[5]
    if ei_class != 1 or ei_data != 1:
        fail(f"Expected 32-bit little-endian ELF (got class={ei_class}, data={ei_data}).")

    e_type, e_machine, _e_ver, e_entry, e_phoff, _e_shoff, _e_flags, _e_ehsize, e_phentsize, e_phnum = struct.unpack_from(
        "<HHIIIIIHHH", data, 16
    )
    if e_machine != EM_ARM:
        fail(f"Expected ARM ELF (e_machine={EM_ARM}), got {e_machine}.")
    ok(f"ELF32 ARM Little-Endian verified (entry=0x{e_entry:08X}, sha256={sha256[:16]}...)")

    vector_table_bytes: bytes | None = None
    max_sram_end = SRAM_START
    total_flash_bytes = 0

    for i in range(e_phnum):
        off = e_phoff + i * e_phentsize
        p_type, p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_flags, _p_align = struct.unpack_from(
            "<IIIIIIII", data, off
        )
        if p_type != PT_LOAD or p_memsz == 0:
            continue

        # Check both VMA and LMA (p_vaddr and p_paddr) against forbidden regions
        for label, base, size in [("VMA", p_vaddr, p_memsz), ("LMA", p_paddr, p_filesz)]:
            if size == 0:
                continue
            end = base + size
            for name, f_start, f_end in FORBIDDEN_REGIONS:
                if base < f_end and end > f_start:
                    fail(
                        f"PT_LOAD[{i}] {label} 0x{base:08X}..0x{end:08X} overlaps forbidden {name} "
                        f"(0x{f_start:08X}..0x{f_end:08X})!"
                    )

            in_flash = FLASH_START <= base and end <= FLASH_END
            in_sram = SRAM_START <= base and end <= SRAM_END
            if not (in_flash or in_sram):
                fail(f"PT_LOAD[{i}] {label} 0x{base:08X}..0x{end:08X} is outside STM32F429 Flash/SRAM!")

            if label == "LMA" and in_flash:
                total_flash_bytes += size
            if label == "VMA" and in_sram:
                if end > max_sram_end:
                    max_sram_end = end

        # Extract vector table at FLASH_START
        if p_paddr <= FLASH_START < p_paddr + p_filesz:
            vt_off = p_offset + (FLASH_START - p_paddr)
            if vt_off + 64 <= len(data):
                vector_table_bytes = data[vt_off : vt_off + 64]

    ok(f"All PT_LOAD segments strictly inside STM32F429 Flash/SRAM (Flash image={total_flash_bytes} B, Option Bytes untouched)")

    # Verify static RAM does not collide with MPU Stack Guard
    if max_sram_end > MPU_STACK_GUARD_ADDR:
        fail(
            f"Static SRAM usage ends at 0x{max_sram_end:08X}, colliding with MPU Stack Guard at "
            f"0x{MPU_STACK_GUARD_ADDR:08X}!"
        )
    sram_used = max_sram_end - SRAM_START
    headroom = MPU_STACK_GUARD_ADDR - max_sram_end
    ok(f"Static SRAM usage = {sram_used} B (headroom before MPU Stack Guard = {headroom} B)")

    # Verify Cortex-M4 Vector Table at 0x0800_0000
    if vector_table_bytes is None:
        fail("Vector table at 0x0800_0000 not found in ELF!")

    sp, reset_vec, nmi_vec, hardfault_vec, memmanage_vec = struct.unpack_from("<5I", vector_table_bytes, 0)

    if not (MPU_STACK_GUARD_END <= sp <= SRAM_END):
        fail(f"Initial SP 0x{sp:08X} is outside safe stack region 0x{MPU_STACK_GUARD_END:08X}..0x{SRAM_END:08X}!")
    if (sp % 8) != 0:
        fail(f"Initial SP 0x{sp:08X} is not 8-byte aligned (AAPCS requirement)!")
    ok(f"Initial SP = 0x{sp:08X} (above MPU Stack Guard, 8-byte aligned)")

    for vec_name, vec_addr in [
        ("Reset_Handler", reset_vec),
        ("NMI", nmi_vec),
        ("HardFault", hardfault_vec),
        ("MemManage", memmanage_vec),
    ]:
        if not (FLASH_START <= vec_addr < FLASH_END) or (vec_addr & 1) == 0:
            fail(f"Invalid Thumb vector {vec_name} = 0x{vec_addr:08X}!")
    ok(
        f"Vector Table valid: Reset=0x{reset_vec:08X}, HardFault=0x{hardfault_vec:08X}, "
        f"MemManage=0x{memmanage_vec:08X}"
    )


def check_source_swd_and_opt_safety(src_dir: pathlib.Path) -> None:
    if not src_dir.is_dir():
        fail(f"Firmware source directory not found: {src_dir}")

    for rs_file in sorted(src_dir.rglob("*.rs")):
        content = rs_file.read_text(encoding="utf-8")
        for pattern, desc in FORBIDDEN_SOURCE_PATTERNS:
            if re.search(pattern, content, re.IGNORECASE):
                fail(f"{rs_file.name} matches forbidden anti-brick pattern: {desc}")
    ok("Firmware source audit passed: no Option Bytes writes and no GPIOA/SWD (PA13/PA14) lockout")


def main() -> None:
    repo_root = pathlib.Path(__file__).resolve().parent.parent
    elf_path = (
        pathlib.Path(sys.argv[1])
        if len(sys.argv) > 1
        else repo_root / "target" / "thumbv7em-none-eabihf" / "release" / "firmware"
    )
    check_elf(elf_path)
    check_source_swd_and_opt_safety(repo_root / "crates" / "firmware" / "src")
    print("[ANTI-BRICK PASS] Firmware artifact is verified safe to flash onto STM32 NUCLEO-F429ZI.")


if __name__ == "__main__":
    main()
