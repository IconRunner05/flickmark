@echo off
rem Measures every performance budget on this PC and leaves only results.txt here.
setlocal
cd /d "%~dp0"

tasklist /FI "IMAGENAME eq flickmark.exe" | find /I "flickmark.exe" >nul
if not errorlevel 1 (
    echo Flickmark is running. Quit it from its tray icon, then run this file again.
    pause
    exit /b 1
)

echo This measures Flickmark's performance budgets. It takes about 2 minutes.
echo Do not touch the keyboard or mouse until it says it is done.
echo It opens and closes the capture overlay and an editor window, and it replaces
echo what is on the clipboard.
pause

del /q flickmark.toml flickmark.log idle.log overlays.log editor.log overlays.txt editor.txt copy.txt probe.md sac.txt split.txt results.txt 2>nul

echo Smart App Control state: > sac.txt
reg query "HKLM\SYSTEM\CurrentControlSet\Control\CI\Policy" /v VerifiedAndReputablePolicyState >> sac.txt 2>&1

rem The waits are pings: timeout refuses the redirected input of release.yml's trial run.
echo [0/5] Warm-up start, not measured
rem The first start of a new exe waits for antivirus to scan it; the start budget is Flickmark's own start.
type nul > flickmark.toml
start "" flickmark.exe --log
call :wait_for "perf start " 120
taskkill /IM flickmark.exe /F >nul 2>&1
ping -n 2 127.0.0.1 >nul
del /q flickmark.log 2>nul

echo [1/5] Idle start: start time, memory and CPU
start "" flickmark.exe --log
rem Memory and CPU are logged 10 s after the tray is ready, however long the start took.
call :wait_for "perf cpu " 120
taskkill /IM flickmark.exe /F >nul 2>&1
ping -n 2 127.0.0.1 >nul
move /y flickmark.log idle.log >nul 2>&1

echo [2/5] Hotkey to overlay, and memory after use
> flickmark.toml echo [hotkeys]
>> flickmark.toml echo region = "Ctrl+Shift+4"
start "" flickmark.exe --log
ping -n 4 127.0.0.1 >nul
flickmark-fieldtest.exe --overlays flickmark.log > overlays.txt 2>&1
taskkill /IM flickmark.exe /F >nul 2>&1
ping -n 2 127.0.0.1 >nul
move /y flickmark.log overlays.log >nul 2>&1

echo [3/5] Editor opened and closed, and memory after it, reported only
> flickmark.toml echo [hotkeys]
>> flickmark.toml echo full_screen = "Ctrl+Shift+7"
start "" flickmark.exe --log
ping -n 4 127.0.0.1 >nul
flickmark-fieldtest.exe --editor flickmark.log > editor.txt 2>&1
taskkill /IM flickmark.exe /F >nul 2>&1
ping -n 2 127.0.0.1 >nul
move /y flickmark.log editor.log >nul 2>&1

echo [4/5] Copy of a 4K region
copy_test.exe a_4k_region_copy --nocapture > copy.txt 2>&1

echo [5/5] Probe, editor bench, monitors and scaling
flickmark-fieldtest.exe --report probe.md >nul 2>&1
rem Another exe's time to main beside Flickmark's says what is the exe and what is this PC.
flickmark-fieldtest.exe --start-split > split.txt 2>&1

flickmark-fieldtest.exe --budgets --exe flickmark.exe --idle idle.log --overlays overlays.log --copy copy.txt --bench probe.md > results.txt 2>&1
for %%F in (sac.txt probe.md split.txt overlays.txt editor.txt copy.txt idle.log overlays.log editor.log) do (
    >> results.txt echo.
    >> results.txt echo ===== %%F
    if exist %%F (type %%F >> results.txt) else (>> results.txt echo missing)
)
del /q flickmark.toml flickmark.log idle.log overlays.log editor.log overlays.txt editor.txt copy.txt probe.md sac.txt split.txt 2>nul

echo.
echo Done. Attach this file to a GitHub issue:
echo %~dp0results.txt
pause
exit /b 0

:wait_for
set waited=0
:wait_for_next
findstr /c:%1 flickmark.log >nul 2>&1 && exit /b 0
if %waited% geq %2 exit /b 1
set /a waited+=1
ping -n 2 127.0.0.1 >nul
goto wait_for_next
