$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot
$cargoCommand = Get-Command cargo -ErrorAction SilentlyContinue
$cargoPath = if ($cargoCommand) { $cargoCommand.Source } else { Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe' }
if (-not (Test-Path -LiteralPath $cargoPath)) { throw 'Install Rust with the MSVC toolchain from https://rustup.rs first.' }
& $cargoPath build --release --locked --bin clearspace
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot 'dist') -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'target\release\clearspace.exe') -Destination (Join-Path $PSScriptRoot 'dist\Clearspace.exe') -Force
Write-Output 'Built dist\Clearspace.exe. Double-click it to open Clearspace.'
