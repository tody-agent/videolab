from __future__ import annotations

import argparse
import json
import logging
import os
import platform
import shutil
import socket
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.request
import webbrowser
from pathlib import Path

from backend.config import augment_runtime_path, is_frozen_app, load_config


def _configure_logging(log_file: Path) -> None:
    """Configure file + stderr logging safely even when GUI bundles have no console."""
    log_file.parent.mkdir(parents=True, exist_ok=True)
    handlers: list[logging.Handler] = [
        logging.FileHandler(log_file, encoding="utf-8"),
    ]
    if sys.stderr is not None:
        handlers.append(logging.StreamHandler(sys.stderr))
    logging.basicConfig(
        level=logging.INFO,
        format="%(asctime)s [%(levelname)s] %(name)s: %(message)s",
        handlers=handlers,
        force=True,
    )


def _is_videolab_healthy(host: str, port: int, timeout: float = 0.8) -> bool:
    url = f"http://{host}:{port}/api/health"
    try:
        with urllib.request.urlopen(url, timeout=timeout) as resp:
            if resp.status != 200:
                return False
            data = json.loads(resp.read().decode("utf-8", errors="ignore"))
            return isinstance(data, dict) and data.get("status") == "ok"
    except (urllib.error.URLError, TimeoutError, OSError, ValueError):
        return False


def _is_port_free(host: str, port: int) -> bool:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            sock.bind((host, port))
            return True
        except OSError:
            return False


def pick_port(host: str = "127.0.0.1", preferred: int = 8420, span: int = 16) -> tuple[int, bool]:
    """Return (port, already_running_videolab).

    If VideoLab is already listening on `preferred`, reuse it so double-clicking
    the desktop app focuses/opens the existing instance cleanly.
    """
    if _is_videolab_healthy(host, preferred):
        return (preferred, True)
    for port in range(preferred, preferred + span):
        if _is_port_free(host, port):
            return (port, False)
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind((host, 0))
        return (int(sock.getsockname()[1]), False)


def open_app_window(url: str) -> None:
    """Open VideoLab in a clean standalone app window (Chrome/Edge --app) or default browser."""
    system = platform.system()
    if system == "Darwin":
        chrome_bins = [
            Path("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
            Path("/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"),
            Path("/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge"),
            Path("/Applications/Arc.app/Contents/MacOS/Arc"),
        ]
        for binary in chrome_bins:
            if binary.is_file():
                try:
                    subprocess.Popen(
                        [str(binary), f"--app={url}"],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    return
                except OSError:
                    pass
        try:
            subprocess.Popen(["open", url], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            return
        except OSError:
            pass
    elif system == "Windows":
        for exe in (
            shutil.which("chrome"),
            shutil.which("msedge"),
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ):
            if exe and Path(exe).is_file():
                try:
                    subprocess.Popen(
                        [str(exe), f"--app={url}"],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    return
                except OSError:
                    pass
    else:
        for cmd in ("google-chrome", "chromium", "chromium-browser", "microsoft-edge"):
            found = shutil.which(cmd)
            if found:
                try:
                    subprocess.Popen(
                        [found, f"--app={url}"],
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    return
                except OSError:
                    pass

    webbrowser.open(url)


def _open_when_ready(host: str, port: int, timeout_sec: float = 25.0) -> None:
    deadline = time.monotonic() + timeout_sec
    url = f"http://{host}:{port}"
    while time.monotonic() < deadline:
        if _is_videolab_healthy(host, port, timeout=0.6):
            open_app_window(url)
            return
        time.sleep(0.25)


def run_self_check() -> int:
    """Verify frozen/source bundle assets, policy rules, and FastAPI app startup."""
    augment_runtime_path()
    cfg = load_config()
    cfg.ensure_dirs()

    from backend.app import create_app
    from backend.pipeline.policy_filter import load_policy_rules

    rules = load_policy_rules()
    if not rules:
        raise RuntimeError("No TikTok Shop VN policy rules loaded")

    index_html = cfg.frontend_dist_dir / "index.html"
    if not index_html.is_file():
        raise RuntimeError(f"Bundled frontend/dist/index.html missing at {index_html}")

    app = create_app(config=cfg)
    if app is None:
        raise RuntimeError("create_app() returned None")

    print(
        json.dumps(
            {
                "status": "ok",
                "frozen": is_frozen_app(),
                "repo_root": str(cfg.repo_root),
                "data_dir": str(cfg.data_dir),
                "frontend_dist": str(index_html),
                "policy_rules_count": len(rules),
            },
            ensure_ascii=False,
        )
    )
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="VideoLab — TikTok Affiliate Video Studio")
    parser.add_argument("--host", default=os.environ.get("VIDEOLAB_HOST", "127.0.0.1"))
    parser.add_argument("--port", type=int, default=int(os.environ.get("PORT", "8420")))
    parser.add_argument("--no-browser", action="store_true", help="Do not launch browser window")
    parser.add_argument("--check", action="store_true", help="Run bundle self-check and exit")
    args = parser.parse_args(argv)

    if args.check:
        return run_self_check()

    augment_runtime_path()
    cfg = load_config()
    cfg.ensure_dirs()
    _configure_logging(cfg.data_dir / "videolab.log")
    logger = logging.getLogger("videolab.launcher")

    port, already_running = pick_port(args.host, args.port)
    url = f"http://{args.host}:{port}"
    if already_running:
        logger.info("VideoLab Studio already running at %s; opening window.", url)
        if not args.no_browser:
            open_app_window(url)
        return 0

    logger.info(
        "Starting VideoLab Studio at %s (frozen=%s, data_dir=%s)",
        url,
        is_frozen_app(),
        cfg.data_dir,
    )

    if not args.no_browser:
        threading.Thread(
            target=_open_when_ready,
            args=(args.host, port),
            daemon=True,
        ).start()

    import uvicorn
    from backend.app import create_app

    app = create_app(config=cfg)
    # Pass log_config=None so uvicorn uses our configured root logger cleanly
    # even when sys.stdout/sys.stderr is None in macOS .app / Windows GUI mode.
    uv_config = uvicorn.Config(
        app=app,
        host=args.host,
        port=port,
        log_config=None,
        access_log=False,
    )
    server = uvicorn.Server(uv_config)
    server.run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
