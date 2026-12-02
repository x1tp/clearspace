[CmdletBinding()]
param(
    [string] $Version,
    [string] $Publisher = $env:MSIX_PUBLISHER,
    [string] $OutputDir,
    [switch] $SkipBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

if (-not $Version) {
    $cargo = Get-Content -LiteralPath (Join-Path $root 'Cargo.toml') -Raw
    $section = [regex]::Match($cargo, '(?m)^\[package\][^\S\r\n]*\r?\n(?<body>[^\[]*)')
    $cargoVersion = [regex]::Match($section.Groups['body'].Value, '(?m)^\s*version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"')
    if (-not $cargoVersion.Success) { throw 'No three-part package version found in Cargo.toml.' }
    $Version = $cargoVersion.Groups[1].Value
}
if ($Version -match '^\d{1,5}(\.\d{1,5}){2}$') { $Version += '.0' }
if ($Version -notmatch '^\d{1,5}(\.\d{1,5}){3}$' -or
    ($Version.Split('.') | Where-Object { [int] $_ -gt 65535 })) {
    throw 'MSIX version must have three or four numeric parts, each between 0 and 65535.'
}
$Version = ($Version.Split('.') | ForEach-Object { [int] $_ }) -join '.'
if (-not $Publisher) { $Publisher = 'CN=windows-apps.co.uk' }
if (-not $OutputDir) { $OutputDir = Join-Path $root 'dist' }

$sdkBins = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/bin'
$makeAppx = Get-ChildItem -Path "$sdkBins/*/x64/makeappx.exe" -File -ErrorAction SilentlyContinue |
    Where-Object { $_.Directory.Parent.Name -as [version] } |
    Sort-Object { [version] $_.Directory.Parent.Name } -Descending |
    Select-Object -First 1 -ExpandProperty FullName
if (-not $makeAppx) {
    $makeAppx = (Get-Command makeappx.exe -CommandType Application -ErrorAction SilentlyContinue |
        Select-Object -First 1).Source
}
if (-not $makeAppx) { throw 'makeappx.exe was not found. Install the Windows SDK.' }

if (-not $SkipBuild) {
    Push-Location -LiteralPath $root
    try {
        cargo build --release --locked --bin clearspace
        if ($LASTEXITCODE -ne 0) { throw "Cargo build failed with exit code $LASTEXITCODE." }
    } finally {
        Pop-Location
    }
}

$templateDir = Join-Path $PSScriptRoot 'msix'
$manifest = Get-Content -LiteralPath (Join-Path $templateDir 'AppxManifest.xml') -Raw
$manifest = $manifest.Replace('{{VERSION}}', $Version).Replace('{{PUBLISHER}}', [System.Security.SecurityElement]::Escape($Publisher))
$assetVersion = $Version -replace '\.0$', ''
$output = Join-Path $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputDir) "Clearspace-$assetVersion-x64.msix"

$stage = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) "msix-$([guid]::NewGuid())")
try {
    $exe = Join-Path $root 'target/release/clearspace.exe'
    $distExe = Join-Path $root 'dist/Clearspace.exe'
    if ($SkipBuild -and (Test-Path -LiteralPath $distExe -PathType Leaf)) { $exe = $distExe }
    if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "Release executable missing: $exe" }
    Copy-Item -LiteralPath $exe -Destination (Join-Path $stage.FullName 'Clearspace.exe')
    Copy-Item -LiteralPath (Join-Path $root 'LICENSE') -Destination $stage.FullName
    Copy-Item -LiteralPath (Join-Path $templateDir 'Assets') -Destination $stage.FullName -Recurse
    Set-Content -LiteralPath (Join-Path $stage.FullName 'AppxManifest.xml') -Value $manifest -Encoding utf8
    New-Item -ItemType Directory -Path (Split-Path -Parent $output) -Force | Out-Null
    & $makeAppx pack /o /d $stage.FullName /p $output
    if ($LASTEXITCODE -ne 0) { throw "MakeAppx pack failed with exit code $LASTEXITCODE." }
} finally {
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}

Write-Output "MSIX: $output"
Write-Output "Bytes: $((Get-Item -LiteralPath $output).Length)"
Write-Output "SHA-256: $((Get-FileHash -LiteralPath $output -Algorithm SHA256).Hash)"
