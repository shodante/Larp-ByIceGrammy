@echo off
rem LIVIANO: juega sin el muestreo (que puede causar tirones). Solo el monitor de frecuencias/temperatura (casi no gasta)
rem y el registro de tirones del propio emulador (play.log.err, lineas "hitch:"). Usalo para medir tirones de verdad.
rem Resultado en logs\monitor.csv. Avisale a Claude al cerrar el juego.
start "monitor" /min python "%~dp0..\..\herramientas\monitor.py" grabar "%~dp0logs\monitor.csv" larp.exe
call "%~dp0series-s.cmd" %*
