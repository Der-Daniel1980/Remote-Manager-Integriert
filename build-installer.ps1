# Baut dist\RemoteManagerIntegriert-Setup-<Version>.exe aus den fertigen Programmen in dist\windows.
# Vorher bauen: build-windows.cmd (Rust unter Windows) oder ./build-windows-wsl.sh (Rust in WSL/Linux).
# Braucht nur das .NET Framework 4.x (csc.exe, in Windows enthalten).
#   powershell -NoProfile -ExecutionPolicy Bypass -File build-installer.ps1
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -eq 'Core') { throw 'Bitte mit Windows PowerShell 5.1 (powershell.exe) ausführen.' }
$root = $PSScriptRoot
$version = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path $csc)) { throw "csc.exe nicht gefunden ($csc)" }
$win = Join-Path $root 'packaging\windows'
$out = Join-Path $root 'dist\installer'
$stage = Join-Path $out 'stage'
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $stage, (Join-Path $stage 'docs') | Out-Null

# 1. Inhalt zusammenstellen
foreach ($f in 'remote-manager-integriert.exe', 'remote-manager-integriert-ssh.exe', 'remote-manager-integriert-cli.exe') { Copy-Item (Join-Path $root "dist\windows\$f") $stage }
Copy-Item (Join-Path $root 'README.md'), (Join-Path $root 'LICENSE') $stage
Copy-Item (Join-Path $root 'docs\*.md') (Join-Path $stage 'docs')
Copy-Item -Recurse (Join-Path $root 'docs\bilder') (Join-Path $stage 'docs')
Copy-Item -Recurse (Join-Path $root 'packaging\licenses') $stage

# 2. Symbol: die PNG-Datei als einziges Bild in eine .ico-Hülle packen
$png = [IO.File]::ReadAllBytes((Join-Path $root 'packaging\remote-manager-integriert.png'))
$ico = Join-Path $out 'setup.ico'
$head = [byte[]](0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0) + [BitConverter]::GetBytes([int]$png.Length) + [BitConverter]::GetBytes([int]22)
[IO.File]::WriteAllBytes($ico, [byte[]]($head + $png))

# 3. Versionsnummer in Quelle und Manifest übernehmen
$v4 = (@($version -split '[^0-9]+' | Where-Object { $_ -ne '' }) + @('0', '0', '0', '0'))[0..3] -join '.'
foreach ($f in 'Setup.cs', 'app.manifest') {
  $txt = [IO.File]::ReadAllText((Join-Path $win $f))
  $txt = $txt -replace '(Assembly(?:File)?Version\(")[^"]*', "`${1}$v4" -replace '(public const string Version = ")[^"]*', "`${1}$version" -replace '(assemblyIdentity version=")[^"]*', "`${1}$v4"
  [IO.File]::WriteAllText((Join-Path $out $f), $txt, (New-Object Text.UTF8Encoding $true))
}

# 4. Uninstall.exe und Setup.exe
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = Join-Path $out 'payload.zip'
[IO.Compression.ZipFile]::CreateFromDirectory($stage, $zip, [IO.Compression.CompressionLevel]::Optimal, $false)
$common = '/nologo', '/optimize+', '/target:winexe', "/win32icon:$ico", "/win32manifest:$(Join-Path $out 'app.manifest')", '/r:System.Windows.Forms.dll', '/r:System.Drawing.dll', '/r:System.IO.Compression.dll', '/r:System.IO.Compression.FileSystem.dll'
$src = Join-Path $out 'Setup.cs'
$uninst = Join-Path $out 'Uninstall.exe'
& $csc @common /define:UNINSTALLER "/out:$uninst" $src
if ($LASTEXITCODE -ne 0) { throw 'Kompilieren von Uninstall.exe fehlgeschlagen' }
$setup = Join-Path $root "dist\RemoteManagerIntegriert-Setup-$version.exe"
& $csc @common "/out:$setup" "/resource:$zip,payload.zip" "/resource:$uninst,Uninstall.exe" $src
if ($LASTEXITCODE -ne 0) { throw 'Kompilieren von Setup.exe fehlgeschlagen' }

# 5. Prüfsumme
$hash = (Get-FileHash -Algorithm SHA256 $setup).Hash.ToLower()
[IO.File]::WriteAllText((Join-Path $root 'dist\SHA256SUMS.txt'), "$hash  $(Split-Path -Leaf $setup)`n")
Write-Host "Fertig: $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
