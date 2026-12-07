@echo off
rem Juega y graba el monitor (CPU, RAM libre, GPU, VRAM cada 5 s) en logs\monitor.csv. Casi no gasta.
rem El emulador ademas anota cada tiron (lineas "hitch:" en logs\play.log). Al cerrar, corre analizar.cmd.
start "monitor" /min python "%~dp0herramientas\monitor.py" grabar "%~dp0logs\monitor.csv" larp.exe
call "%~dp0series-s.cmd" %*
