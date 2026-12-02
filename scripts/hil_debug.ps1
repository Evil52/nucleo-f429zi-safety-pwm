<#
.SYNOPSIS
  Safe Flash + Deterministic Hardware Register Verification for STM32 NUCLEO-F429ZI.
  - Runs Anti-Brick ELF validation BEFORE touching the target MCU.
  - Fails hard (exit 1) if hardware/GDB tools are unavailable unless -VerifyOnly is specified.
#>
param(
    [int]$GdbPort = 61234,
    [switch]$VerifyOnly
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$ElfPath = Join-Path $RepoRoot "target\thumbv7em-none-eabihf\release\firmware"

function Find-StTool([string]$Filter) {
    $cmd = Get-Command ($Filter -replace '\*','') -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $ideRoots = Get-ChildItem "C:\Program Files\STM32CubeIDE*" -Directory -ErrorAction SilentlyContinue
    foreach ($r in $ideRoots) {
        $found = Get-ChildItem -Path (Join-Path $r.FullName "STM32CubeIDE\plugins") -Recurse -Filter $Filter -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

Push-Location $RepoRoot
try {
    Write-Host "=== Step 1: Build Release Firmware ===" -ForegroundColor Cyan
    cargo build -p firmware --target thumbv7em-none-eabihf --release
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed" }

    Write-Host "=== Step 2: Anti-Brick ELF & Source Gate ===" -ForegroundColor Cyan
    python (Join-Path $PSScriptRoot "verify_elf_anti_brick.py") $ElfPath
    if ($LASTEXITCODE -ne 0) { throw "Anti-Brick verification FAILED! Aborting flash." }

    if ($VerifyOnly) {
        Write-Host "VerifyOnly mode complete (offline ELF checks passed; hardware NOT tested)." -ForegroundColor Yellow
        exit 0
    }

    Write-Host "=== Step 3: Hardware GDB Register Verification ===" -ForegroundColor Cyan
    $gdb = Find-StTool "arm-none-eabi-gdb.exe"
    $gdbServer = Find-StTool "ST-LINK_gdbserver.exe"
    $progCli = Find-StTool "STM32_Programmer_CLI.exe"

    if (-not $gdb -or -not $gdbServer -or -not $progCli) {
        Write-Error "Required hardware verification tools (arm-none-eabi-gdb / ST-LINK_gdbserver / STM32_Programmer_CLI) not found! Refusing to pass HIL verification."
        exit 1
    }

    $progDir = Split-Path -Parent $progCli
    $sa = @("-p", "$GdbPort", "-d", "-m", "0", "-k", "-e", "-cp", "`"$progDir`"")
    $srv = Start-Process -FilePath $gdbServer -ArgumentList $sa -PassThru -WindowStyle Hidden

    try {
        $ready = $false
        for ($i = 0; $i -lt 20; $i++) {
            Start-Sleep -Milliseconds 500
            $tcp = New-Object System.Net.Sockets.TcpClient
            try {
                $tcp.Connect("127.0.0.1", $GdbPort)
                $tcp.Close()
                $ready = $true
                break
            } catch {
                $tcp.Close()
            }
        }
        if (-not $ready) {
            throw "ST-LINK_gdbserver failed to open port $GdbPort (is NUCLEO-F429ZI connected?)."
        }

        & $gdb -batch `
            -ex "set pagination off" `
            -ex "set confirm off" `
            -ex "target extended-remote localhost:$GdbPort" `
            -ex "load" `
            -ex "monitor reset" `
            -ex "hbreak HardFault" `
            -ex "hbreak MemoryManagement" `
            -ex "hbreak firmware::watchdog::feed_iwdg" `
            -ex "ignore 3 10" `
            -ex "continue" `
            -x (Join-Path $PSScriptRoot "gdb_verify_regs.gdb") `
            $ElfPath
        if ($LASTEXITCODE -ne 0) {
            throw "Hardware register verification FAILED (exit code $LASTEXITCODE)!"
        }
    } finally {
        if ($srv -and -not $srv.HasExited) {
            Stop-Process -Id $srv.Id -Force -ErrorAction SilentlyContinue
        }
    }
} finally {
    Pop-Location
}
