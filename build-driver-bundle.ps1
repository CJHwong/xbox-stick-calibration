# Run on x64 Windows to build the executable with the signed driver installers.
[CmdletBinding()]
param([switch]$StageOnly)

$ErrorActionPreference = 'Stop'
$driverFolder = Join-Path $PSScriptRoot 'drivers'
New-Item -ItemType Directory -Path $driverFolder -Force | Out-Null
$assets = @(
    @('ViGEmBus_1.22.0_x64_x86_arm64.exe',
      'https://github.com/nefarius/ViGEmBus/releases/download/v1.22.0/ViGEmBus_1.22.0_x64_x86_arm64.exe',
      '89220A7865076B342892F98865F3499FB7C4CFD673159E89D352C360FD014C6A'),
    @('HidHide_1.5.230_x64.exe',
      'https://github.com/nefarius/HidHide/releases/download/v1.5.230.0/HidHide_1.5.230_x64.exe',
      'F4BBBCB82E6258641B887C74BC81C4C5F66E4AA811808DFC304347687B7605F6'),
    @('ViGEmBus-LICENSE.txt',
      'https://raw.githubusercontent.com/nefarius/ViGEmBus/v1.22.0/LICENSE',
      '3959f6ca50466675190590dfd024585744b6456ae7d39a3222e6550d62882586'),
    @('HidHide-LICENSE.txt',
      'https://raw.githubusercontent.com/nefarius/HidHide/v1.5.230.0/LICENSE',
      'dda125a551892437670dd59552afda9a838a48a33941d9f8f4ee6129dc7c8649')
)
function Confirm-Asset($Path, $Hash, $Name) {
    if ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Hash) {
        throw "Checksum mismatch for $Name."
    }
    if ($Name.EndsWith('.exe')) {
        $signature = Get-AuthenticodeSignature -LiteralPath $Path
        if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '^CN=Nefarius Software Solutions e\.U\.,') {
            throw "Could not verify the Nefarius signature on $Name."
        }
    }
}
foreach ($asset in $assets) {
    $name, $url, $hash = $asset
    $path = Join-Path $driverFolder $name
    if (Test-Path -LiteralPath $path) {
        Confirm-Asset $path $hash $name
        continue
    }
    $temporary = Join-Path $driverFolder ("$PID-$name")
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $temporary
        Confirm-Asset $temporary $hash $name
        Move-Item -LiteralPath $temporary -Destination $path
    } finally {
        if (Test-Path -LiteralPath $temporary) { Remove-Item -LiteralPath $temporary }
    }
}
if (!$StageOnly) {
    cargo build --release --locked --features bundled-drivers --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml')
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
