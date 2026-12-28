@echo off
setlocal
set "ROOT_DIR=%~dp0.."
if not defined PORT set "PORT=8420"

if not exist "%ROOT_DIR%\.venv\Scripts\uvicorn.exe" (
  echo Chua tim thay .venv\Scripts\uvicorn.exe. Hay cai dat moi truong Python truoc.
  exit /b 1
)

echo ==> VideoLab Studio dang khoi dong tai http://127.0.0.1:%PORT%
"%ROOT_DIR%\.venv\Scripts\uvicorn.exe" backend.app:app --app-dir "%ROOT_DIR%" --host 127.0.0.1 --port %PORT%
