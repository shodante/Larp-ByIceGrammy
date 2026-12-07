@echo off
rem COMPLETO: ademas del monitor, mide en que funciones gasta CPU el emulador (logs\muestreo.json).
rem OJO: el muestreo detiene hilos del juego 400 veces por segundo y puede meter tirones. Para jugar normal usa jugar-liviano.cmd.
start "muestreo" /min python "%~dp0herramientas\muestreo.py" grabar "%~dp0logs\muestreo.json" 1800 larp.exe
start "monitor" /min python "%~dp0herramientas\monitor.py" grabar "%~dp0logs\monitor.csv" larp.exe
call "%~dp0series-s.cmd" %*
