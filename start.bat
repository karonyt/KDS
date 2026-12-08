@echo off
chcp 65001 > nul
rem KDS: tools\windows\kds.ps1 start を呼ぶ。要るソフトは .kds-cache に自動で入れる（管理者の権限は要らない）。
title KDS
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\windows\kds.ps1" start %*
echo.
pause
