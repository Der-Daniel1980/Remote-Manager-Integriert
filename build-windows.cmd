@echo off
rem Baut Remote Manager RustDesk unter Windows und legt die Programme in dist\windows ab.
rem Mit der GNU-Toolchain (rustup ohne Visual Studio) werden zwei kleine Hilfsprogramme aus tools\dlltool-shim
rem genutzt: dlltool-shim (Importbibliotheken per lld-link) und gcc-lld (Linken mit lld statt GNU-ld).
rem Mit der MSVC-Toolchain reicht ein normales „cargo build --release“.
setlocal
cd /d "%~dp0"
set "PATH=%USERPROFILE%\.cargo\bin;%PATH%"
rem Fehlen die rustup-Starter (z. B. von der Endpoint-Security entfernt), die installierte stable-Toolchain direkt nutzen
if not exist "%USERPROFILE%\.cargo\bin\cargo.exe" for /d %%T in ("%USERPROFILE%\.rustup\toolchains\stable-*") do set "PATH=%%T\bin;%PATH%"

rustc -vV | findstr /C:"host: x86_64-pc-windows-gnu" >nul
if errorlevel 1 goto :build

cargo build --release --manifest-path tools\dlltool-shim\Cargo.toml || goto :fail
set "SHIMS=%~dp0tools\dlltool-shim\target\release"
set "RUSTFLAGS=-C dlltool=%SHIMS%\dlltool-shim.exe -C linker=%SHIMS%\gcc-lld.exe"

:build
cargo build --release || goto :fail
if not exist dist\windows mkdir dist\windows
copy /y target\release\remote-manager-rustdesk.exe dist\windows\ >nul || goto :fail
copy /y target\release\remote-manager-rustdesk-ssh.exe dist\windows\ >nul || goto :fail
copy /y target\release\remote-manager-rustdesk-cli.exe dist\windows\ >nul || goto :fail
echo.
echo Fertig: %CD%\dist\windows\remote-manager-rustdesk.exe
exit /b 0

:fail
echo.
echo BUILD FEHLGESCHLAGEN
exit /b 1
