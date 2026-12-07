@echo off
rem Informe de la ultima partida: fps en zonas pesadas, tirones y su causa, VRAM, RAM y temperaturas.
rem Queda en logs\informe.txt y se muestra aqui.
python "%~dp0herramientas\analizar.py" "%~dp0." > "%~dp0logs\informe.txt" 2>&1
type "%~dp0logs\informe.txt"
pause
