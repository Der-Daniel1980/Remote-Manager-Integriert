# Baut aus den fertigen Programmen beide Setups (docs\MODULE.md) und dist\SHA256SUMS:
#   dist\windows               -> dist\RemoteManagerIntegriert-Setup.exe
#   dist\windows-ohne-rustdesk -> dist\RemoteManagerIntegriert-ohne-RustDesk-Setup.exe
# Die Namen bleiben bei jeder Version gleich: Das eingebaute Update sucht genau danach (docs\UPDATE.md). Linux-Pakete, die schon in dist
# liegen (build-linux.sh paket), kommen mit in die Prüfsummen.
# Vorher bauen: ./build-windows-wsl.sh (Rust in WSL/Linux).
# Braucht nur das .NET Framework 4.x (csc.exe, in Windows enthalten).
#   powershell -NoProfile -ExecutionPolicy Bypass -File build-installer.ps1
#   -Updatetest: nur zum Prüfen der Updates (docs\UPDATE.md §5), eigener Ordner und eigener Eintrag unter „Apps“
param([switch]$Updatetest)
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -eq 'Core') { throw 'Bitte mit Windows PowerShell 5.1 (powershell.exe) ausführen.' }
$root = $PSScriptRoot
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path $csc)) { throw "csc.exe nicht gefunden ($csc)" }
$win = Join-Path $root 'packaging\windows'
$out = Join-Path $root 'dist\installer'
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null

# 1. Symbol: die PNG-Datei als einziges Bild in eine .ico-Hülle packen
$png = [IO.File]::ReadAllBytes((Join-Path $root 'packaging\remote-manager-integriert.png'))
$ico = Join-Path $out 'setup.ico'
$head = [byte[]](0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0) + [BitConverter]::GetBytes([int]$png.Length) + [BitConverter]::GetBytes([int]22)
[IO.File]::WriteAllBytes($ico, [byte[]]($head + $png))

# 2. Versionsnummer in Quelle und Manifest übernehmen
$v4 = (@($version -split '[^0-9]+' | Where-Object { $_ -ne '' }) + @('0', '0', '0', '0'))[0..3] -join '.'
foreach ($f in 'Setup.cs', 'app.manifest') {
  $txt = [IO.File]::ReadAllText((Join-Path $win $f))
  $txt = $txt -replace '(Assembly(?:File)?Version\(")[^"]*', "`${1}$v4" -replace '(public const string Version = ")[^"]*', "`${1}$version" -replace '(assemblyIdentity version=")[^"]*', "`${1}$v4"
  [IO.File]::WriteAllText((Join-Path $out $f), $txt, (New-Object Text.UTF8Encoding $true))
}

# 3. Je Fassung: Inhalt zusammenstellen, Uninstall.exe und Setup.exe
Add-Type -AssemblyName System.IO.Compression.FileSystem
function Build-Setup([string]$programs, [string]$name, [string[]]$define, [string]$licenses) {
  if ($Updatetest) { $define += '/define:UPDATETEST' }
  $work = Join-Path $out $name
  $stage = Join-Path $work 'stage'
  New-Item -ItemType Directory -Force $stage, (Join-Path $stage 'docs') | Out-Null
  foreach ($f in 'remote-manager-integriert.exe', 'remote-manager-integriert-ssh.exe', 'remote-manager-integriert-cli.exe') { Copy-Item (Join-Path $root "dist\$programs\$f") $stage }
  Copy-Item (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE') $stage
  Copy-Item (Join-Path $root 'docs\*.md') (Join-Path $stage 'docs')
  Copy-Item -Recurse (Join-Path $root 'docs\bilder') (Join-Path $stage 'docs')
  Copy-Item -Recurse (Join-Path $root 'packaging\licenses') $stage
  if ($licenses) { Copy-Item -Force (Join-Path $root "packaging\$licenses\*") (Join-Path $stage 'licenses') }

  $zip = Join-Path $work 'payload.zip'
  [IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
  $common = @('/nologo', '/optimize+', '/target:winexe', "/win32icon:$ico", "/win32manifest:$(Join-Path $out 'app.manifest')", '/r:System.Windows.Forms.dll', '/r:System.Drawing.dll', '/r:System.IO.Compression.dll', '/r:System.IO.Compression.FileSystem.dll') + $define
  $src = Join-Path $out 'Setup.cs'
  $uninst = Join-Path $work 'Uninstall.exe'
  & $csc @common /define:UNINSTALLER "/out:$uninst" $src | Out-Host
  if ($LASTEXITCODE -ne 0) { throw 'Kompilieren von Uninstall.exe fehlgeschlagen' }
  $setup = Join-Path $root "dist\$name.exe"
  & $csc @common "/out:$setup" "/resource:$zip,payload.zip" "/resource:$uninst,Uninstall.exe" $src | Out-Host
  if ($LASTEXITCODE -ne 0) { throw 'Kompilieren von Setup.exe fehlgeschlagen' }
  $setup
}
$setups = @(
  (Build-Setup 'windows' 'RemoteManagerIntegriert-Setup' @() ''),
  (Build-Setup 'windows-ohne-rustdesk' 'RemoteManagerIntegriert-ohne-RustDesk-Setup' @('/define:OHNE_RUSTDESK') 'licenses-ohne-rustdesk')
)

# 4. Prüfsummen
$packages = @(Get-ChildItem (Join-Path $root 'dist') -Filter 'RemoteManagerIntegriert*-Linux-x86_64.tar.gz' | ForEach-Object { $_.FullName })
$sums = foreach ($s in $setups + $packages) { "$((Get-FileHash -Algorithm SHA256 $s).Hash.ToLower())  $(Split-Path -Leaf $s)`n" }
[IO.File]::WriteAllText((Join-Path $root 'dist\SHA256SUMS'), ($sums -join ''))
foreach ($s in $setups) { Write-Host "Fertig: $s, Version $version ($([math]::Round((Get-Item $s).Length / 1MB, 1)) MB)" }
