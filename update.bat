@echo off
chcp 65001 > nul
rem KDS のアップデート: tools\windows\kds.ps1 update を呼ぶ。要るソフトは .kds-cache に自動で入れる（管理者の権限は要らない）。
title KDS のアップデート
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0tools\windows\kds.ps1" update %*
echo.
pause
