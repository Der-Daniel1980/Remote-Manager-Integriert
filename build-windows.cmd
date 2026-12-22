@echo off
rem Baut die Windows-Programme in WSL und legt sie in dist\windows ab. Direkt unter Windows geht es bei dieser Fassung nicht:
rem Der Sitzungskern braucht C-Bibliotheken, die build-windows-wsl.sh selbst baut (Werkzeuge dafuer: docs\KERN.md).
cd /d "%~dp0"
wsl.exe -- bash -l ./build-windows-wsl.sh
if errorlevel 1 (
  echo BUILD FEHLGESCHLAGEN
  exit /b 1
)
echo Fertig: %CD%\dist\windows\remote-manager-integriert.exe
