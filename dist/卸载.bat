@echo off
chcp 65001 >nul
echo ============================================
echo   JYZip 卸载
echo ============================================
cd /d "%~dp0"
jyzip.exe --uninstall
