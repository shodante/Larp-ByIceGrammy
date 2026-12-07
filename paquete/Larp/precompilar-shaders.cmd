@echo off
echo Preparando todos los shaders. Se cierra solo al terminar. No juegues mientras tanto.
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0bin\launch.ps1" -SeriesS -SkipIntro -Precompile %*
echo Listo: shaders preparados.
pause
