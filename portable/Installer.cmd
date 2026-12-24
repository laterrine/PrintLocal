@echo off
cd /d "%~dp0"
python -c "import tkinter" || (echo Python 3 et Tk sont requis. & pause & exit /b 1)
set "APP=%LOCALAPPDATA%\PrintLocal-0.7"
if exist "%APP%" (echo Installation deja presente. & pause & exit /b 1)
mkdir "%APP%" || exit /b 1
for %%F in (Reader.exe PrintLocal.pyw *.txt) do copy "%%F" "%APP%\" >nul || exit /b 1
powershell -NoProfile -Command "$w=New-Object -ComObject WScript.Shell; $s=$w.CreateShortcut($w.SpecialFolders('Programs')+'\PrintLocal 0.7.lnk'); $s.TargetPath=(Get-Command pythonw.exe).Source; $s.Arguments=[char]34+$env:APP+'\PrintLocal.pyw'+[char]34; $s.Save()"
pause
