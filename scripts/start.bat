@echo off
setlocal
set "ROOT_DIR=%~dp0.."
set "BIN=%ROOT_DIR%\target\release\videolab-studio.exe"

if not exist "%BIN%" (
  echo Chua tim thay videolab-studio.exe. Dang build frontend va Rust release...
  pushd "%ROOT_DIR%"
  call pnpm --dir frontend install
  call pnpm --dir frontend build
  call cargo build --release
  popd
)

"%BIN%" %*
