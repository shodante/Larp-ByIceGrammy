@echo off
rem Informe completo de la ultima partida (fps A/B, tirones, frame, VRAM, monitor). Queda en logs\informe.txt
python "%~dp0..\..\herramientas\analizar.py" "%~dp0." > "%~dp0logs\informe.txt" 2>&1
type "%~dp0logs\informe.txt"
pause
