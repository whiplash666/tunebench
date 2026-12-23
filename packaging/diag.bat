@echo off
set OUT=%TEMP%\tunebench-diag.txt
set APP=%ProgramFiles%\TuneBench
set LNK=%PUBLIC%\Desktop\TuneBench.lnk
del "%LOCALAPPDATA%\TuneBench\start.log" 2>nul
echo Uruchamiam TuneBench ze skrotu, poczekaj 30 sekund...
echo === system > "%OUT%"
ver >> "%OUT%"
echo === folder programu >> "%OUT%"
dir "%APP%" >> "%OUT%" 2>&1
echo === skrot >> "%OUT%"
powershell -NoProfile -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:LNK); 'cel: '+$s.TargetPath; 'argumenty: '+$s.Arguments; 'folder: '+$s.WorkingDirectory" >> "%OUT%" 2>&1
start "" "%LNK%"
ping -n 31 127.0.0.1 >nul
echo === proces >> "%OUT%"
tasklist | findstr /i tunebench >> "%OUT%" 2>&1
echo === dziennik startu >> "%OUT%"
type "%LOCALAPPDATA%\TuneBench\start.log" >> "%OUT%" 2>&1
echo === awarie >> "%OUT%"
wevtutil qe Application /c:3 /rd:true /f:text /q:"*[System[Provider[@Name='Application Error']]]" >> "%OUT%" 2>&1
notepad "%OUT%"
