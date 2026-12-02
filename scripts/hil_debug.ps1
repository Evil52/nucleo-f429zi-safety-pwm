<#
.SYNOPSIS
  Safe Flash + Hardware Register Verification for STM32 NUCLEO-F429ZI.
  Always runs Anti-Brick ELF validation BEFORE touching the target MCU.
#>
param(
    [int]$GdbPort = 61234,
    [switch]$VerifyOnly
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$ElfPath = Join-Path $RepoRoot "target\thumbv7em-none-eabihf\release\firmware"

Write-Host "=== Step 1: Build Release Firmware ===" -ForegroundColor Cyan
Push-Location $RepoRoot
try {
    cargo build -p firmware --target thumbv7em-none-eabihf --release
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed" }

    Write-Host "=== Step 2: Anti-Brick ELF & Source Gate ===" -ForegroundColor Cyan
    python (Join-Path $PSScriptRoot "verify_elf_anti_brick.py") $ElfPath
    if ($LASTEXITCODE -ne 0) { throw "Anti-Brick verification FAILED! Aborting flash." }

    if ($VerifyOnly) {
        Write-Host "VerifyOnly mode complete." -ForegroundColor Green
        exit 0
    }

    Write-Host "=== Step 3: Hardware GDB Register Verification ===" -ForegroundColor Cyan
    $gdb = Get-Command arm-none-eabi-gdb -ErrorAction SilentlyContinue
    if (-not $gdb) {
        Write-Warning "arm-none-eabi-gdb not found in PATH. Start ST-LINK_gdbserver (port $GdbPort) or OpenOCD (port 3333) and run:"
        Write-Host "  arm-none-eabi-gdb -batch -ex `"target extended-remote localhost:$GdbPort`" -ex `"load`" -ex `"monitor reset run`" -ex `"shell sleep 1`" -ex `"monitor halt`" -x scripts\gdb_verify_regs.gdb $ElfPath"
        exit 0
    }

    & $gdb.Source -batch `
        -ex "target extended-remote localhost:$GdbPort" `
        -ex "load" `
        -ex "monitor reset" `
        -ex "continue &" `
        -ex "shell timeout /t 1 /nobreak > NUL" `
        -ex "interrupt" `
        -x (Join-Path $PSScriptRoot "gdb_verify_regs.gdb") `
        $ElfPath
    if ($LASTEXITCODE -ne 0) { throw "Hardware register verification FAILED!" }
} finally {
    Pop-Location
}
