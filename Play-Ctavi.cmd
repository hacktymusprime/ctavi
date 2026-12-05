@echo off
setlocal EnableExtensions DisableDelayedExpansion
if /i "%~1"=="pareto-residency" shift
if /i "%~1"=="-Language" (
  if "%~2"=="" goto usage
  set "CTAVI_MENU_LANGUAGE=%~2"
  shift
  shift
)
if not "%~1"=="" goto usage
if not defined CTAVI_GAME_DIR set "CTAVI_GAME_DIR=%~dp0..\NVIDIA.Xbox.v1.0.2.1"
if not exist "%CTAVI_GAME_DIR%\game_scarlett_master.exe" (
  call :show_error "launcher.batch.game_missing" "Set CTAVI_GAME_DIR to your own dump folder containing game_scarlett_master.exe."
  exit /b 2
)
set "runner=%~dp0ctavi-3d-rtx-pareto-residency.exe"
if not exist "%runner%" set "runner=%~dp0target\release\ctavi.exe"
if not exist "%runner%" (
  call :show_error "launcher.batch.runner_missing" "Extract the Windows release or run cargo build --release --locked -p ctavi."
  exit /b 2
)
if not defined CTAVI_AMBIENT_AIR set "CTAVI_AMBIENT_AIR=1.5"
if not defined CTAVI_CACHE_DIR if defined CTAVI_HOME set "CTAVI_CACHE_DIR=%CTAVI_HOME%\cache-pareto"
if not defined CTAVI_CACHE_DIR set "CTAVI_CACHE_DIR=%LOCALAPPDATA%\Ctavi\cache-pareto"
if not defined CTAVI_TEXTURE_NO_WAIT set "CTAVI_TEXTURE_NO_WAIT=1"
if not defined CTAVI_RELAY set "CTAVI_RELAY=2"
if not defined CTAVI_WIDE_BACK set "CTAVI_WIDE_BACK=1"
if not defined CTAVI_CARD_REHASH_RUNS set "CTAVI_CARD_REHASH_RUNS=1"
if not defined CTAVI_JOIN_COPIES set "CTAVI_JOIN_COPIES=1"
if not defined CTAVI_INDIRECT_WINDOW set "CTAVI_INDIRECT_WINDOW=1"
if not defined CTAVI_RELAY_COPY set "CTAVI_RELAY_COPY=1"
if not defined CTAVI_CARD_STEPS set "CTAVI_CARD_STEPS=2"
if not defined CTAVI_INDIRECT_BATCH set "CTAVI_INDIRECT_BATCH=2"
if not defined CTAVI_MAP_THREADS set "CTAVI_MAP_THREADS=1"
if not defined CTAVI_CARD_AWAKE set "CTAVI_CARD_AWAKE=0"
if not defined CTAVI_SHOW_AFTER set "CTAVI_SHOW_AFTER=1"
if not defined CTAVI_AMBIENT set "CTAVI_AMBIENT=0.8"
if not defined CTAVI_THIN set "CTAVI_THIN=1"
if not defined CTAVI_JOIN_PARTS set "CTAVI_JOIN_PARTS=8"
if not defined CTAVI_UPLOAD_AHEAD set "CTAVI_UPLOAD_AHEAD=1"
if not defined CTAVI_LEVELS_ON_DEMAND set "CTAVI_LEVELS_ON_DEMAND=1"
if not defined CTAVI_CARD_BUFFERS_MIN_KB set "CTAVI_CARD_BUFFERS_MIN_KB=64"
if not defined CTAVI_LOG if not defined RUST_LOG set "CTAVI_LOG=warn"
"%runner%" run "%CTAVI_GAME_DIR%\game_scarlett_master.exe" --console series-s --execute
exit /b %errorlevel%

:usage
call :show_error "launcher.batch.usage" "Usage: Play-Ctavi.cmd [pareto-residency] [-Language LANG]"
exit /b 2

:show_error
if not exist "%~dp0scripts\locale.ps1" goto fallback_error
if not exist "%~dp0locales\en.json" goto fallback_error
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\locale.ps1" -CtaviKey "%~1"
exit /b

:fallback_error
echo %~2 1>&2
exit /b
