@echo off
rem COMPLETO: mide en que funciones gasta CPU el emulador (muestreo.py) y ademas vigila frecuencias/temperatura (monitor.py).
rem OJO: el muestreo detiene hilos del juego 400 veces por segundo y puede meter tirones. Para medir tirones usa jugar-liviano.cmd.
rem Resultados en logs\muestreo.json y logs\monitor.csv. Avisale a Claude al cerrar el juego.
start "muestreo" /min python "%~dp0..\..\herramientas\muestreo.py" grabar "%~dp0logs\muestreo.json" 1800 larp.exe
start "monitor" /min python "%~dp0..\..\herramientas\monitor.py" grabar "%~dp0logs\monitor.csv" larp.exe
call "%~dp0series-s.cmd" %*
