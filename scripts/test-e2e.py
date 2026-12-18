#!/usr/bin/env python3
"""Rust-only daemon/CLI and staged Swift App E2E over isolated sockets."""
from __future__ import annotations

import json
import os
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
STAGE = ROOT / ".build/product"
TIMEOUT = 8.0


def run(command: list[str], *, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        command,
        cwd=ROOT,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        check=True,
    )


def capture(command: list[str], env: dict[str, str]) -> tuple[int, str, str]:
    result = subprocess.run(
        command,
        cwd=ROOT,
        env=env,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    return result.returncode, result.stdout, result.stderr


def isolated_home_env(root: Path) -> dict[str, str]:
    """Give CLI subprocesses a clean config home.

    The legacy init.lua diagnostic is emitted for any CLI command when the
    operator's real ~/.config/spool/init.lua exists; tests that assert empty
    stderr must not inherit it (ticket 03 harness isolation gap).
    """
    env = os.environ.copy()
    home = root / "home"
    home.mkdir(exist_ok=True)
    env["HOME"] = str(home)
    env["CFFIXED_USER_HOME"] = str(home)
    return env


def rpc(
    socket_path: Path,
    method: str,
    request_id: str,
    timeout: float = 3.0,
    params: dict[str, str] | None = None,
) -> dict:
    request: dict[str, object] = {"id": request_id, "method": method}
    if params is not None:
        request["params"] = params
    payload = json.dumps(request).encode()
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    client.settimeout(timeout)
    try:
        client.connect(str(socket_path))
        client.sendall(payload)
        client.shutdown(socket.SHUT_WR)
        chunks = bytearray()
        while True:
            chunk = client.recv(4096)
            if not chunk:
                break
            chunks.extend(chunk)
            try:
                return json.loads(chunks)
            except json.JSONDecodeError:
                continue
        return json.loads(chunks)
    finally:
        client.close()


def wait_until(predicate, description: str, timeout: float = TIMEOUT) -> None:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        time.sleep(0.025)
    raise AssertionError(f"timed out waiting for {description}")


def is_live(socket_path: Path) -> bool:
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as client:
            client.settimeout(0.1)
            client.connect(str(socket_path))
        return True
    except OSError:
        return False


def spawn(command: list[str], env: dict[str, str], stdout_path: Path) -> subprocess.Popen:
    output = stdout_path.open("ab")
    process = subprocess.Popen(
        command,
        cwd=ROOT,
        env=env,
        stdin=subprocess.DEVNULL,
        stdout=output,
        stderr=subprocess.STDOUT,
    )
    output.close()
    return process


def wait_exit(process: subprocess.Popen, expected: int | None = None) -> int:
    try:
        status = process.wait(timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=2)
        raise AssertionError(f"process {process.pid} did not exit")
    if expected is not None and status != expected:
        raise AssertionError(f"process {process.pid} exited {status}, expected {expected}")
    return status


def terminate(process: subprocess.Popen | None) -> None:
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=2)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=2)


def read_log(path: Path) -> str:
    try:
        return path.read_text()
    except FileNotFoundError:
        return ""


def read_profile_ratios(path: Path, space_id: str) -> list[float]:
    payload = json.loads(path.read_text())
    return payload["spaces"][space_id]


def assert_log_stages(path: Path) -> None:
    text = read_log(path)
    for stage in ("appkit_ready", "ipc_ready", "rpc_answered", "stopped"):
        if f'"stage":"{stage}"' not in text:
            raise AssertionError(f"missing lifecycle stage {stage!r} in {path}")


def lifecycle_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    env["SPOOL_E2E_QUIT_RESPONSE_DELAY_MS"] = "400"
    no_daemon = run([str(binary), "status"], env=env)
    assert "Spool System & Daemon Status" in no_daemon.stdout
    assert "Daemon State (via Local IPC):      ⚪️ Not Running" in no_daemon.stdout
    assert "Active System Windows:" in no_daemon.stdout
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "Rust lifecycle daemon")
        status = rpc(socket_path, "status", "e2e-status")
        assert status["success"] is True
        assert status["data"]["daemon"] == "running"
        assert status["data"]["schema"] == "spool-rpc-v1"
        assert status["data"]["managedWindows"] == "0"
        assert status["data"]["tilingEnabled"] is True
        # A missing config is a supported state: the daemon runs on the bundled
        # defaults and never creates config.toml. Assert the defaults actually
        # reached the engine instead of asserting a file exists.
        config_path = root / "config.toml"
        if config_path.exists():
            raise AssertionError(
                "the Rust daemon must not create config.toml for a missing config"
            )
        if (
            "using built-in defaults (the file is not created automatically)"
            not in read_log(root / "daemon.out")
        ):
            raise AssertionError(
                "the Rust daemon did not report built-in defaults for a missing config"
            )
        start = next(
            (
                json.loads(line)["fields"]
                for line in read_log(log_path).splitlines()
                if '"stage":"start"' in line
            ),
            None,
        )
        if start is None:
            raise AssertionError("the Rust daemon did not log its startup config")
        if start["config"] != str(config_path):
            raise AssertionError(f"daemon read the wrong config path: {start['config']!r}")
        if start["configSpacePadding"] != {"top": 6, "bottom": 6, "left": 6, "right": 6}:
            raise AssertionError(
                f"daemon did not resolve the default space padding: {start['configSpacePadding']!r}"
            )
        if start["configContainerPadding"] != 6:
            raise AssertionError(
                f"daemon did not resolve the default container padding: {start['configContainerPadding']!r}"
            )
        if start["keyBindings"] <= 0:
            raise AssertionError(
                "daemon did not resolve the bundled default keybindings"
            )

        status_cli = run([str(binary), "status"], env=env)
        assert "Daemon State (via Local IPC):      🟢 Active" in status_cli.stdout
        assert "Managed Windows: 0" in status_cli.stdout
        assert "Schema:          spool-rpc-v1" in status_cli.stdout
        assert "Displays and Spaces:" in status_cli.stdout
        assert "Active System Windows:" in status_cli.stdout

        second = subprocess.run(
            [str(binary), "run"],
            cwd=ROOT,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=TIMEOUT,
        )
        assert second.returncode != 0, "a second daemon must fail explicitly"

        quit_response = rpc(socket_path, "quit", "e2e-quit", timeout=30)
        assert quit_response["success"] is True
        assert quit_response["data"] == {"status": "shutting_down", "unrestored": 0}
        wait_exit(daemon, 0)
        assert not config_path.exists(), (
            "a full daemon lifecycle must never create config.toml"
        )
        assert not socket_path.exists(), "quit must remove the socket"
        assert_log_stages(log_path)
        text = read_log(log_path)
        assert text.index('"stage":"shutdown_restore_started"') < text.index(
            '"stage":"shutdown_restore_completed"'
        ) < text.rindex('"stage":"rpc_answered"') < text.index('"stage":"stopped"')
    finally:
        terminate(daemon)


def quit_survives_client_disconnect(binary: Path, root: Path) -> None:
    """The quit cleanup is command-driven even when the response cannot be delivered."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "daemon for disconnected quit")
        client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            client.connect(str(socket_path))
            client.sendall(json.dumps({"id": "quit-without-reader", "method": "quit"}).encode())
            time.sleep(0.15)
        finally:
            client.close()
        wait_exit(daemon, expected=0)
        wait_until(lambda: not socket_path.exists(), "disconnected quit socket cleanup")
        daemon_log = read_log(log_path)
        assert '"stage":"stopped"' in daemon_log
        assert '"reason":"quit_rpc"' in daemon_log
    finally:
        terminate(daemon)


def sigkill_recovery(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    first = spawn([str(binary), "run"], env, root / "sigkill-first.out")
    wait_until(lambda: is_live(socket_path), "daemon before SIGKILL")
    first.kill()
    wait_exit(first)
    assert socket_path.exists(), "SIGKILL should leave a stale socket entry"

    recovered = spawn([str(binary), "run"], env, root / "sigkill-recovered.out")
    try:
        wait_until(lambda: is_live(socket_path), "daemon after stale-socket recovery")
        assert rpc(socket_path, "status", "recovery-status")["success"] is True
        quit_cli = run([str(binary), "daemon", "quit"], env=env)
        assert "Spool daemon terminated" in quit_cli.stdout
        wait_exit(recovered, 0)
    finally:
        terminate(recovered)


def signal_shutdown(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "daemon before SIGTERM")
        wait_until(
            lambda: '"stage":"run_loop_enter"' in read_log(log_path),
            "daemon signal handlers to become ready",
        )
        daemon.terminate()
        wait_exit(daemon, 0)
        assert not socket_path.exists(), "signal shutdown must remove the socket"
        text = read_log(log_path)
        for stage in ("shutdown_restore_started", "shutdown_restore_completed", "stopped"):
            count = text.count(f'"stage":"{stage}"')
            assert count == 1, f"expected exactly one {stage!r}, got {count}"
        assert '"stage":"rpc_answered"' not in text, "signal shutdown must not invent an RPC response"
        assert text.index('"stage":"shutdown_restore_started"') < text.index(
            '"stage":"shutdown_restore_completed"'
        ) < text.index('"stage":"stopped"')
        assert '"reason":"signal"' in text
    finally:
        terminate(daemon)


def instance_lock(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    lock_path = Path(str(socket_path) + ".lock")
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
    try:
        import fcntl
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        contender = subprocess.run(
            [str(binary), "run"],
            cwd=ROOT,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=TIMEOUT,
        )
        assert contender.returncode != 0, "Rust daemon ignored an externally held instance lock"
    finally:
        os.close(fd)


def real_app_autolaunch(root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    app = spawn([str(STAGE / "SpoolApp")], env, root / "SpoolApp.out")
    try:
        wait_until(lambda: is_live(socket_path), "real SpoolApp to launch its sibling Rust daemon")
        wait_until(
            lambda: '"method":"status"' in read_log(log_path),
            "real SpoolApp to request status",
        )
        assert rpc(socket_path, "status", "app-status")["success"] is True
        assert rpc(socket_path, "quit", "app-quit")["success"] is True
        wait_until(lambda: not is_live(socket_path), "App-owned daemon to quit")
        assert not socket_path.exists()
    finally:
        terminate(app)


def real_app_exit_owned_daemon_over_ipc(root: Path) -> None:
    """App ownership means termination sends one IPC quit and waits up to 30s."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    report_path = root / "app-report.jsonl"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    env["SPOOL_E2E_APP_SCENARIO"] = "app-exit"
    env["SPOOL_E2E_APP_REPORT"] = str(report_path)
    app = spawn([str(STAGE / "SpoolApp")], env, root / "SpoolApp.out")
    try:
        wait_until(lambda: is_live(socket_path), "App-owned daemon launch")
        wait_exit(app, expected=0)
        wait_until(lambda: not is_live(socket_path), "App exit to IPC-quit its daemon")
        assert not socket_path.exists()
        daemon_log = read_log(log_path)
        assert '"method":"quit"' in daemon_log
        assert '"category":"ipc"' in daemon_log
        report = read_json_lines(report_path)
        assert any(
            entry.get("event") == "record-state" and entry.get("daemonRunning") is True
            for entry in report
        )
    finally:
        terminate(app)


def real_app_exit_preserves_external_daemon(root: Path) -> None:
    """An App that discovered an external daemon exits without owning or stopping it."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    report_path = root / "app-report.jsonl"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(STAGE / "spool"), "run"], env, root / "daemon.out")
    app = None
    try:
        wait_until(lambda: is_live(socket_path), "external daemon")
        app = spawn(
            [str(STAGE / "SpoolApp")],
            {
                **env,
                "SPOOL_E2E_APP_SCENARIO": "app-exit",
                "SPOOL_E2E_APP_REPORT": str(report_path),
            },
            root / "SpoolApp.out",
        )
        wait_exit(app, expected=0)
        assert is_live(socket_path), "App exit must not terminate an external daemon"
        assert rpc(socket_path, "status", "external-after-app-exit")["success"] is True
        daemon_log = read_log(log_path)
        assert '"method":"quit"' not in daemon_log
    finally:
        terminate(app)
        if is_live(socket_path):
            rpc(socket_path, "quit", "external-cleanup", timeout=30)
        terminate(daemon)




def read_json_lines(path: Path) -> list[dict]:
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def real_app_menu_all_actions(root: Path) -> None:
    """Drive every real App menu action and the App-visible RPC surface over the staged Rust UDS."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    report_path = root / "app-report.jsonl"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_FLOATING_TREE"] = "1"
    env["SPOOL_E2E_APP_SCENARIO"] = "menu-all"
    env["SPOOL_E2E_APP_REPORT"] = str(report_path)
    app = spawn([str(STAGE / "SpoolApp")], env, root / "SpoolApp.out")
    try:
        try:
            status = app.wait(timeout=35)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait(timeout=2)
            raise AssertionError("real SpoolApp menu automation did not finish")
        assert status == 0, f"SpoolApp menu automation exited {status}"
        wait_until(lambda: not is_live(socket_path), "menu automation daemon shutdown")
        assert not socket_path.exists()

        report = read_json_lines(report_path)
        menu_titles = {
            entry["title"]
            for entry in report
            if entry.get("event") == "menu-action"
        }
        expected_titles = {
            "Reconcile",
            "Enable Tiling",
            "Focus Left",
            "Focus Right",
            "Focus Up",
            "Focus Down",
            "Focus Previous",
            "Focus Next",
            "Focus First",
            "Focus Last",
            "Focus Floating Window",
            "Focus Tiling Window",
            "Swap Focused Left",
            "Swap Focused Right",
            "Swap Focused Up",
            "Swap Focused Down",
            "Move Focused to First Slot",
            "Move Focused to Last Slot",
            "Rescue Offscreen Windows",
            "Stop Daemon",
            "Start Daemon",
            "Quit Spool",
        }
        if menu_titles != expected_titles:
            raise AssertionError(
                f"App menu actions missing: {expected_titles - menu_titles}; "
                f"unexpected: {menu_titles - expected_titles}"
            )
        direct_methods = {
            entry["method"]
            for entry in report
            if entry.get("event") == "rpc"
        }
        if direct_methods != {"moveWindow", "resizeWindow", "swap", "layout", "status"}:
            raise AssertionError(f"App direct RPC coverage mismatch: {direct_methods}")
        states = [
            (entry.get("running"), entry.get("reached"))
            for entry in report
            if entry.get("event") == "daemon-state"
        ]
        assert states == [(True, True), (False, True), (True, True)], states
        assert any(
            entry.get("event") == "record-state" and entry.get("daemonRunning") is True
            for entry in report
        )

        daemon_log = read_log(log_path)
        methods = set()
        for line in daemon_log.splitlines():
            try:
                event = json.loads(line)
            except json.JSONDecodeError:
                continue
            if event.get("stage") == "rpc_received":
                methods.add(event.get("fields", {}).get("method"))
        expected_methods = {
            "status",
            "reconcile",
            "focus",
            "toggle",
            "rescue",
            "swap",
            "layout",
            "quit",
            "moveWindow",
            "resizeWindow",
        }
        if methods != expected_methods:
            raise AssertionError(
                f"App emitted RPC coverage missing {expected_methods - methods}: {methods}"
            )
    finally:
        terminate(app)


def real_app_status_timeout(root: Path) -> None:
    """Prove the App's real 3-second UDS timeout flips the menu to not running."""
    socket_path = root / "spool.sock"
    report_path = root / "app-report.jsonl"
    stop = threading.Event()

    def serve() -> None:
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        server.settimeout(0.1)
        try:
            server.bind(str(socket_path))
            server.listen(8)
            while not stop.is_set():
                try:
                    client, _ = server.accept()
                except socket.timeout:
                    continue
                with client:
                    request: dict = {}
                    chunks = bytearray()
                    while not stop.is_set():
                        try:
                            chunk = client.recv(4096)
                        except socket.timeout:
                            continue
                        if not chunk:
                            break
                        chunks.extend(chunk)
                        try:
                            request = json.loads(chunks)
                            break
                        except json.JSONDecodeError:
                            continue
                    if not chunks or not request:
                        continue
                    method = request.get("method")
                    if method == "status":
                        response = {
                            "id": request["id"],
                            "success": True,
                            "data": {"tilingEnabled": True, "managedWindows": "0"},
                        }
                        client.sendall(json.dumps(response).encode())
                    elif method == "reconcile":
                        # Keep the connection open beyond the App's three-second
                        # timeout. This is the real IPCClient timeout path.
                        time.sleep(5)
        finally:
            server.close()

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    wait_until(lambda: is_live(socket_path), "timeout fake UDS")

    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_E2E_APP_SCENARIO"] = "status-timeout"
    env["SPOOL_E2E_APP_REPORT"] = str(report_path)
    app = spawn([str(STAGE / "SpoolApp")], env, root / "SpoolApp.out")
    try:
        try:
            status = app.wait(timeout=15)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait(timeout=2)
            raise AssertionError("real SpoolApp timeout scenario did not finish")
        assert status == 0, f"SpoolApp timeout scenario exited {status}"
        report = read_json_lines(report_path)
        assert any(entry.get("event") == "menu-action" and entry.get("title") == "Reconcile" for entry in report)
        assert any(
            entry.get("event") == "record-state" and entry.get("daemonRunning") is False
            for entry in report
        ), report
    finally:
        stop.set()
        terminate(app)
        try:
            socket_path.unlink()
        except FileNotFoundError:
            pass


def real_app_stage_manager_status(root: Path) -> None:
    """Prove the staged App reads Stage Manager pause facts repeatedly over Local IPC."""
    socket_path = root / "spool.sock"
    report_path = root / "app-report.jsonl"
    stop = threading.Event()
    active_after: dict[str, float] = {}

    def serve() -> None:
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        server.settimeout(0.1)
        try:
            server.bind(str(socket_path))
            server.listen(8)
            while not stop.is_set():
                try:
                    client, _ = server.accept()
                except socket.timeout:
                    continue
                with client:
                    request: dict = {}
                    chunks = bytearray()
                    while not stop.is_set():
                        try:
                            chunk = client.recv(4096)
                        except socket.timeout:
                            continue
                        if not chunk:
                            break
                        chunks.extend(chunk)
                        try:
                            request = json.loads(chunks)
                            break
                        except json.JSONDecodeError:
                            continue
                    if not chunks or not request:
                        continue
                    if request.get("method") != "status":
                        response = {
                            "id": request["id"],
                            "success": False,
                            "error": "Paused by Stage Manager (pauseReason=stageManager)",
                        }
                    else:
                        paused = time.monotonic() < active_after["at"]
                        response = {
                            "id": request["id"],
                            "success": True,
                            "data": {
                                "version": "0.3.0",
                                "schema": "spool-rpc-v1",
                                "tilingEnabled": True,
                                "effectiveTilingEnabled": not paused,
                                "pauseReason": "stageManager" if paused else "none",
                                "managedWindows": "0",
                                "focusedWindowID": "none",
                            },
                        }
                    client.sendall(json.dumps(response).encode())
        finally:
            server.close()

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    wait_until(lambda: is_live(socket_path), "Stage Manager fake UDS")
    active_after["at"] = time.monotonic() + 1.0

    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_E2E_APP_SCENARIO"] = "stage-manager-status"
    env["SPOOL_E2E_APP_REPORT"] = str(report_path)
    app = spawn([str(STAGE / "SpoolApp")], env, root / "SpoolApp.out")
    try:
        try:
            status = app.wait(timeout=15)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait(timeout=2)
            raise AssertionError("real SpoolApp Stage Manager scenario did not finish")
        assert status == 0, f"SpoolApp Stage Manager scenario exited {status}"
        states = [
            entry
            for entry in read_json_lines(report_path)
            if entry.get("event") == "record-state"
        ]
        assert len(states) == 2, states
        assert states[0]["menuStatus"] == "暂停（Stage Manager）", states
        assert states[0]["layoutEnabled"] is False, states
        assert states[0]["userTilingEnabled"] is True, states
        assert states[0]["effectiveTilingEnabled"] is False, states
        assert states[0]["pauseReason"] == "stageManager", states
        assert states[1]["menuStatus"] == "Daemon: running", states
        assert states[1]["layoutEnabled"] is True, states
        assert states[1]["effectiveTilingEnabled"] is True, states
        assert "pauseReason" not in states[1], states
    finally:
        stop.set()
        terminate(app)
        socket_path.unlink(missing_ok=True)


def rust_stage_manager_pause(binary: Path, root: Path) -> None:
    """Exercise the real daemon/CLI pause fields and RPC rejection through UDS."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    env["SPOOL_E2E_STAGE_MANAGER"] = "on"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "Stage Manager daemon")
        status = rpc(socket_path, "status", "stage-manager-status")
        assert status["success"] is True, status
        data = status["data"]
        assert data["tilingEnabled"] is True, data
        assert data["effectiveTilingEnabled"] is False, data
        assert data["pauseReason"] == "stageManager", data

        for index, method in enumerate(("reconcile", "layout", "focus")):
            rejected = rpc(socket_path, method, f"stage-manager-reject-{index}")
            assert rejected["success"] is False, rejected
            assert "Stage Manager" in rejected["error"], rejected
            assert "stageManager" in rejected["error"], rejected

        cli_status = run([str(binary), "status"], env=env)
        assert "User Tiling:     Enabled" in cli_status.stdout
        assert "Effective Tiling: Paused" in cli_status.stdout
        assert "Pause Reason:    stageManager" in cli_status.stdout

        toggled = rpc(socket_path, "toggle", "stage-manager-toggle")
        assert toggled == {
            "id": "stage-manager-toggle",
            "success": True,
            "data": {"tiling": False},
        }, toggled
        after_toggle = rpc(socket_path, "status", "stage-manager-after-toggle")["data"]
        assert after_toggle["tilingEnabled"] is False, after_toggle
        assert after_toggle["effectiveTilingEnabled"] is False, after_toggle
        assert after_toggle["pauseReason"] == "stageManager", after_toggle

        assert rpc(socket_path, "quit", "stage-manager-quit", timeout=30)["success"] is True
        wait_exit(daemon, expected=0)
    finally:
        terminate(daemon)



def fake_rpc_error_round_trip(
    binary: Path,
    args: list[str],
    env: dict[str, str],
    error: str,
) -> tuple[tuple[int, str, str], dict]:
    """Like `fake_rpc_round_trip`, but the fake daemon answers `success: false`."""
    socket_path = Path(env["SPOOL_SOCKET_PATH"])
    try:
        socket_path.unlink()
    except FileNotFoundError:
        pass
    captured: dict = {}
    ready = threading.Event()

    def serve() -> None:
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            server.bind(str(socket_path))
            server.listen(1)
            ready.set()
            client, _ = server.accept()
            with client:
                chunks = bytearray()
                while True:
                    chunk = client.recv(4096)
                    if not chunk:
                        break
                    chunks.extend(chunk)
                    try:
                        captured.update(json.loads(chunks))
                        break
                    except json.JSONDecodeError:
                        continue
                payload = json.dumps({"id": captured["id"], "success": False, "error": error}).encode()
                try:
                    client.sendall(payload)
                except BrokenPipeError:
                    pass
        finally:
            server.close()

    return _run_fake_server(binary, args, env, serve, ready, captured)


def fake_rpc_round_trip(
    binary: Path,
    args: list[str],
    env: dict[str, str],
    response_data: dict,
) -> tuple[tuple[int, str, str], dict]:
    socket_path = Path(env["SPOOL_SOCKET_PATH"])
    try:
        socket_path.unlink()
    except FileNotFoundError:
        pass
    captured: dict = {}
    ready = threading.Event()

    def serve() -> None:
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            server.bind(str(socket_path))
            server.listen(1)
            ready.set()
            client, _ = server.accept()
            with client:
                chunks = bytearray()
                while True:
                    chunk = client.recv(4096)
                    if not chunk:
                        break
                    chunks.extend(chunk)
                    try:
                        captured.update(json.loads(chunks))
                        break
                    except json.JSONDecodeError:
                        continue
                payload = json.dumps(
                    {"id": captured["id"], "success": True, "data": response_data}
                ).encode()
                try:
                    client.sendall(payload)
                except BrokenPipeError:
                    pass
        finally:
            server.close()

    return _run_fake_server(binary, args, env, serve, ready, captured)


def _run_fake_server(
    binary: Path,
    args: list[str],
    env: dict[str, str],
    serve,
    ready: threading.Event,
    captured: dict,
) -> tuple[tuple[int, str, str], dict]:
    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    if not ready.wait(TIMEOUT):
        raise AssertionError("fake UDS server did not bind")
    result = capture([str(binary), *args], env)
    thread.join(timeout=TIMEOUT)
    if thread.is_alive():
        raise AssertionError("fake UDS server did not finish")
    Path(env["SPOOL_SOCKET_PATH"]).unlink(missing_ok=True)
    return result, captured


def command_surface(binary: Path, root: Path) -> None:
    env = isolated_home_env(root)
    env["SPOOL_SOCKET_PATH"] = str(root / "fake.sock")
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    def check(
        label: str,
        args: list[str],
        data: dict,
        *,
        stdout: str | None = None,
        request_method: str | None = None,
        params: dict[str, str] | None = None,
        expected_code: int = 0,
    ) -> None:
        result, request = fake_rpc_round_trip(binary, args, env, data)
        code, output, error = result
        if code != expected_code or error:
            raise AssertionError(f"{label} failed: {result!r}")
        if stdout is not None and stdout not in output:
            raise AssertionError(f"{label} stdout missing {stdout!r}: {output!r}")
        expected_method = request_method or (args[1] if args[0] in {"action", "daemon"} else args[0])
        if request.get("method") != expected_method:
            raise AssertionError(f"{label} sent {request!r}, expected method {expected_method!r}")
        if request.get("params") != params:
            raise AssertionError(f"{label} params {request.get('params')!r} != {params!r}")

    check(
        "rescue complete",
        ["rescue"],
        {"status": "rescued", "scanned": 4, "offscreen": 4, "moved": 4, "unreadable": 0},
        stdout="Rescued all offscreen parked windows",
    )
    check(
        "rescue partial",
        ["rescue"],
        {"status": "rescued", "scanned": 4, "offscreen": 4, "moved": 3, "unreadable": 0},
        stdout="moved 3 of 4",
        expected_code=1,
    )
    check(
        "rescue unreadable",
        ["rescue"],
        {"status": "rescued", "scanned": 3, "offscreen": 0, "moved": 0, "unreadable": 3},
        stdout="could not be read",
        expected_code=1,
    )
    check(
        "rescue empty",
        ["rescue"],
        {"status": "rescued", "scanned": 2, "offscreen": 0, "moved": 0, "unreadable": 0},
        stdout="Nothing to rescue",
    )
    check("quit restored", ["daemon", "quit"], {"status": "shutting_down", "unrestored": 0}, stdout="terminated")
    check(
        "quit incomplete",
        ["daemon", "quit"],
        {"status": "shutting_down", "unrestored": 2},
        stdout="2 window(s)",
        expected_code=1,
    )
    # The #77 failure run: an unreadable restore inventory leaves windows
    # parked, so quit must not exit cleanly even though the RPC succeeded.
    check(
        "quit enumeration failure",
        ["daemon", "quit"],
        {"status": "shutting_down", "unrestored": 8},
        stdout="⚠️  Spool daemon terminated, but 8 window(s) could not be moved back on screen.",
        expected_code=1,
    )
    check("reconcile ran", ["action", "reconcile"], {"status": "ran"}, stdout="Reconcile ran")
    check("reconcile queued", ["action", "reconcile"], {"status": "queued"}, stdout="Reconcile queued")
    check("reconcile disabled", ["action", "reconcile"], {"status": "disabled"}, stdout="Reconcile disabled")
    check("toggle enabled", ["daemon", "toggle"], {"tiling": True}, stdout="Enabled")
    check("toggle paused", ["daemon", "toggle"], {"tiling": False}, stdout="Paused")
    check(
        "layout swap",
        ["action", "layout", "swap", "right"],
        {"status": "swapped", "containerA": "t:101", "containerB": "t:102"},
        stdout="Swapped chain windows",
        params={"operation": "swap", "direction": "right"},
    )
    check(
        "layout swap no neighbour",
        ["action", "layout", "swap", "left"],
        {"outcome": "noNeighbour"},
        stdout="no window in that direction",
        params={"operation": "swap", "direction": "left"},
    )
    check(
        "layout insert",
        ["action", "layout", "insert", "42", "3"],
        {"status": "inserted", "slot": 3},
        stdout="Inserted window #42 at slot 3",
        params={"operation": "insert", "windowId": "42", "slot": "3"},
    )
    check(
        "layout insert unknown window",
        ["action", "layout", "insert", "99", "0"],
        {"outcome": "unknownWindow"},
        stdout="unknownWindow",
        params={"operation": "insert", "windowId": "99", "slot": "0"},
        expected_code=1,
    )
    check(
        "layout profile set",
        ["action", "layout", "profile", "set", "1", "0.4"],
        {"status": "applied"},
        stdout="Set slot 1 ratio to 0.4",
        params={"operation": "profileSet", "slot": "1", "ratio": "0.4"},
    )
    check(
        "layout profile reset",
        ["action", "layout", "reset"],
        {"status": "applied"},
        stdout="Reset the current Space Slot Profile",
        params={"operation": "reset"},
    )
    check(
        "layout profile undo reset",
        ["action", "layout", "undoReset"],
        {"status": "applied"},
        stdout="Restored the Slot Profile",
        params={"operation": "undoReset"},
    )
    for invalid_ratio in ("0", "1", "-0.1", "NaN", "inf"):
        # `--` keeps clap from reading a negative ratio as a flag, so the ratio
        # validator (not argument parsing) is the thing under test.
        code, output, error = capture(
            [str(binary), "action", "layout", "profile", "set", "0", "--", invalid_ratio], env
        )
        if code != 1 or error or "Invalid ratio" not in output:
            raise AssertionError(
                f"invalid profile ratio {invalid_ratio!r} was not rejected locally: "
                f"{(code, output, error)!r}"
            )
    check(
        "layout insert invalid slot",
        ["action", "layout", "insert", "42", "99"],
        {"outcome": "invalidSlot"},
        stdout="invalidSlot",
        params={"operation": "insert", "windowId": "42", "slot": "99"},
        expected_code=1,
    )
    for direction in ("left", "right", "up", "down", "first", "last", "next", "prev", "floating", "tiling"):
        check(
            f"focus {direction}",
            ["action", "focus", direction],
            {"focusedWindow": "42"},
            stdout=f"Focus shifted {direction}",
            params={"direction": direction},
        )
    check(
        "swap direction",
        ["action", "swap", "right"],
        {"status": "swapped", "containerA": "t:101", "containerB": "t:102"},
        stdout="Swapped containers t:101 and t:102",
        params={"direction": "right"},
    )
    check(
        "swap no neighbour",
        ["action", "swap", "left"],
        {"outcome": "noNeighbour"},
        stdout="no window in that direction",
        params={"direction": "left"},
    )
    check(
        "swap explicit",
        ["action", "swap", "t:101", "t:102"],
        {"status": "swapped"},
        stdout="Swapped containers t:101 and t:102",
        params={"containerA": "t:101", "containerB": "t:102"},
    )
    check(
        "swap rejected",
        ["action", "swap", "t:101", "t:101"],
        {"outcome": "sameContainer"},
        stdout="sameContainer",
        params={"containerA": "t:101", "containerB": "t:101"},
        expected_code=1,
    )
    check(
        "tree human",
        ["action", "tree"],
        {"spaces": []},
        stdout="(No initialized Spaces)",
        request_method="tree",
        params=None,
    )
    check(
        "tree json",
        ["action", "tree", "--json"],
        {"spaces": []},
        stdout='"spaces"',
        request_method="tree",
        params=None,
    )
    check(
        "space switch next",
        ["action", "space", "switch", "next"],
        {"outcome": "switched"},
        stdout="space next: switched",
        request_method="switchSpace",
        params={"direction": "next"},
    )
    check(
        "space move prev with follow",
        ["action", "space", "move", "prev", "--follow"],
        {"outcome": "moved"},
        stdout="space prev: moved",
        request_method="moveContainerToSpace",
        params={"direction": "prev", "follow": "true"},
    )
    check(
        "display focus right",
        ["action", "display", "focus", "right"],
        {"outcome": "focused"},
        stdout="display right: focused",
        request_method="focusDisplay",
        params={"direction": "right"},
    )
    check(
        "display focus by id",
        ["action", "display", "focus", "display-uuid"],
        {"outcome": "focused"},
        stdout="display display-uuid: focused",
        request_method="focusDisplay",
        params={"displayId": "display-uuid"},
    )
    check(
        "display focus missing id",
        ["action", "display", "focus", "missing-display"],
        {"outcome": "failed"},
        stdout="failed",
        request_method="focusDisplay",
        params={"displayId": "missing-display"},
        expected_code=1,
    )
    check(
        "display move by id",
        ["action", "display", "move", "display-uuid"],
        {"outcome": "noNeighbour"},
        stdout="noNeighbour",
        request_method="moveContainerToDisplay",
        params={"displayId": "display-uuid"},
    )
    check(
        "display move requires tiling",
        ["action", "display", "move", "right", "--follow"],
        {"outcome": "requiresTilingContainer"},
        stdout="requiresTilingContainer",
        request_method="moveContainerToDisplay",
        params={"direction": "right", "follow": "true"},
        expected_code=1,
    )
    for command, method in (("move", "moveWindow"), ("resize", "resizeWindow")):
        for outcome in ("applied", "refused", "clamped(Rect(x: 1.0, y: 2.0, w: 300.0, h: 200.0))", "noFloatingFocus"):
            check(
                f"{command} outcome {outcome}",
                ["action", command, "right"],
                {"outcome": outcome},
                stdout=outcome,
                request_method=method,
                params={"direction": "right"},
            )
    for outcome in ("applied", "failed", "refused", "clamped(Rect(x: 1.0, y: 2.0, w: 300.0, h: 200.0))", "noFloatingFocus"):
        check(
            f"floating move outcome {outcome}",
            ["action", "floating", "move", "--dx", "-24.5", "--dy", "13"],
            {"outcome": outcome},
            stdout=f"Floating move: {outcome}",
            request_method="floatingMove",
            params={"dx": "-24.5", "dy": "13"},
        )
    for layer, text in (
        ("tiled", "now tiled"),
        ("floating", "now floating"),
        ("none", "no switchable window"),
        ("future", "unknown layer"),
    ):
        check(
            f"toggle floating {layer}",
            ["action", "toggleFloating"],
            {"layer": layer},
            stdout=text,
            request_method="toggleFloating",
        )

    argument_failures = (
        ["action", "layout"],
        ["action", "layout", "swap"],
        ["action", "layout", "swap", "diagonal"],
        ["action", "layout", "swap", "left", "extra"],
        ["action", "layout", "insert", "not-a-window", "0"],
        ["action", "layout", "insert", "42", "not-a-slot"],
        ["action", "layout", "insert", "42"],
        ["action", "focus"],
        ["action", "swap"],
        ["action", "swap", "diagonal"],
        ["action", "swap", "4200123"],
        ["action", "move"],
        ["action", "resize"],
        ["action", "floating"],
        ["action", "floating", "move"],
        ["action", "floating", "move", "--dx", "24"],
        ["action", "floating", "move", "--dx", "NaN", "--dy", "1"],
        ["action", "floating", "move", "--dx", "1", "--dy", "inf"],
        ["action", "floating", "move", "--dx", "1", "--dy", "2", "extra"],
    )
    for args in argument_failures:
        code, output, error = capture([str(binary), *args], env)
        # clap usage errors go to stderr; the local validators (invalid ratio,
        # non-finite floating move) still print on stdout. Either way the
        # process must exit 1 before it opens the socket.
        if code != 1 or not (output or error):
            raise AssertionError(f"expected a pre-transport argument failure for {args}: {(code, output, error)!r}")

    missing, _ = fake_rpc_round_trip(binary, ["rescue"], env, {})
    if missing[0] != 1 or "returned no outcome counts" not in missing[1]:
        raise AssertionError(f"rescue missing payload did not fail explicitly: {missing!r}")

    dead_env = env.copy()
    dead_env["SPOOL_SOCKET_PATH"] = str(root / "not-running.sock")
    for args in (
        ["action", "reconcile"],
        ["daemon", "toggle"],
        ["action", "toggleFloating"],
        ["action", "layout", "swap", "left"],
        ["action", "layout", "insert", "42", "0"],
        ["action", "focus", "right"],
        ["action", "focus", "floating"],
        ["action", "focus", "tiling"],
        ["action", "swap", "left"],
        ["action", "swap", "t:101", "t:102"],
        ["action", "tree"],
        ["action", "space", "switch", "next"],
        ["action", "space", "move", "prev", "--follow"],
        ["action", "display", "focus", "right"],
        ["action", "display", "move", "right"],
        ["action", "floating", "move", "--dx", "24", "--dy", "-13"],
        ["action", "move", "right"],
        ["action", "resize", "down"],
        ["action", "rules", "explain", "42"],
        ["action", "rules", "undo", "42"],
        ["action", "rpc", "status"],
        ["daemon", "quit"],
        ["daemon", "toggle"],
    ):
        code, output, error = capture([str(binary), *args], dead_env)
        # Ticket 149/02: every daemon command shares one diagnostic, on stderr,
        # and exits 1 so a `set -e` script sees the failure.
        expected = (
            f"Could not reach the Spool daemon at {dead_env['SPOOL_SOCKET_PATH']}. "
            "Start it with `spool run`."
        )
        if code != 1:
            raise AssertionError(f"daemon-missing exit for {args}: {code}, expected 1")
        if expected not in error:
            raise AssertionError(
                f"daemon-missing diagnostic missing for {args}: stderr={error!r} stdout={output!r}"
            )
        if output:
            raise AssertionError(f"daemon-missing command wrote stdout for {args}: {output!r}")

    # Ticket 146/02: `rescue` is dual-mode. No daemon listening means a local
    # standalone rescue; the empty-desktop seam keeps it off the real desktop.
    for args in (["rescue"], ["rescue", "--standalone"]):
        code, output, error = capture([str(binary), *args], dead_env)
        if code != 0 or error or "[standalone]" not in output or "Nothing to rescue" not in output:
            raise AssertionError(f"standalone rescue failed for {args}: {(code, output, error)!r}")
        if args == ["rescue"] and "Spool daemon is not running" not in output:
            raise AssertionError(f"offline fallback notice missing for {args}: {output!r}")
        if args == ["rescue", "--standalone"] and "Spool daemon is not running" in output:
            raise AssertionError(f"--standalone must skip the daemon: {output!r}")
    code, output, error = capture([str(binary), "rescue", "--unknown"], dead_env)
    if code != 1 or output or "unexpected argument '--unknown'" not in error:
        raise AssertionError(f"rescue unknown flag did not fail: {(code, output, error)!r}")
    denied, _ = fake_rpc_error_round_trip(binary, ["rescue"], env, "Accessibility permission is not granted")
    if denied[0] != 1 or "Accessibility permission is not granted" not in denied[1] or "[standalone]" in denied[1]:
        raise AssertionError(f"rescue permission error must fail without fallback: {denied!r}")


def cli_surface(binary: Path, root: Path) -> None:
    env = isolated_home_env(root)
    env["SPOOL_SOCKET_PATH"] = str(root / "not-running.sock")
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    for args in (["--help"], ["-h"], ["help"]):
        code, output, error = capture([str(binary), *args], env)
        if code != 0 or error or "Modern macOS Tiling Window Manager (Rust + i3wm)" not in output:
            raise AssertionError(f"help surface failed for {args}: {(code, output, error)!r}")
    for args in (["--version"], ["-v"], ["version"]):
        code, output, error = capture([str(binary), *args], env)
        if code != 0 or error or not output.startswith("Spool (i3wm-style Tiling Window Manager for macOS)"):
            raise AssertionError(f"version surface failed for {args}: {(code, output, error)!r}")
    # Usage errors: clap prints them on stderr and the CLI exits 1. This covers
    # the removed top-level spellings (now unknown commands), missing
    # subcommands, extra positional arguments, and invalid values.
    for args in (
        ["retile"],
        ["rpc"],
        ["focus", "right"],
        ["swap", "left"],
        ["tree"],
        ["space", "switch", "next"],
        ["display", "focus", "right"],
        ["move", "right"],
        ["resize", "down"],
        ["floating", "move", "--dx", "1", "--dy", "2"],
        ["toggleFloating"],
        ["layout", "reset"],
        ["reconcile"],
        ["toggle"],
        ["quit"],
        ["rules", "explain", "42"],
        ["rules", "undo", "42"],
        ["action"],
        ["daemon"],
        ["action", "focus", "right", "extra"],
        ["action", "move", "right", "extra"],
        ["action", "resize", "right", "extra"],
        ["action", "swap", "left", "extra", "ignored"],
        ["config"],
        ["config", "unknown"],
        ["config", "path", "extra"],
        ["config", "check", "extra"],
        ["config", "reset", "extra"],
        ["config", "show", "extra"],
        ["action", "layout", "swap", "diagonal"],
        ["action", "layout", "insert", "42"],
        ["daemon", "quit", "extra"],
        ["daemon", "restart"],
    ):
        code, output, error = capture([str(binary), *args], env)
        if code != 1 or output or not error:
            raise AssertionError(f"argument/help exit mismatch for {args}: {(code, output, error)!r}")

    # Help at every depth is exit 0 on stdout with nothing on stderr.
    for args in (
        ["action", "--help"],
        ["daemon", "--help"],
        ["action", "space", "--help"],
        ["action", "space", "move", "next", "--follow", "--help"],
        ["action", "rules", "--help"],
        ["config", "--help"],
        ["-h"],
    ):
        code, output, error = capture([str(binary), *args], env)
        if code != 0 or error or "Usage: spool" not in output:
            raise AssertionError(f"layered help failed for {args}: {(code, output, error)!r}")

    response_data = {"nested": [1, True, "value", None], "object": {"ok": True, "count": 2}}
    result, request = fake_rpc_round_trip(binary, ["action", "rpc", "focus", "direction:left"], env, response_data)
    code, output, error = result
    if code != 0 or error:
        raise AssertionError(f"rpc surface failed: {result!r}")
    envelope = json.loads(output)
    envelope.pop("id", None)
    if envelope != {"success": True, "data": response_data}:
        raise AssertionError(f"rpc nested response changed shape: {envelope!r}")
    if request.get("method") != "focus" or request.get("params") != {"direction": "left"}:
        raise AssertionError(f"rpc request shape mismatch: {request!r}")

    # `status` is native: no daemon means exit 0 with the local summary.
    # `action rpc` is a daemon command: no daemon means exit 1 with the shared diagnostic.
    code, output, error = capture([str(binary), "status"], env)
    if code != 0 or error or "Not Running" not in output:
        raise AssertionError(f"daemon-missing status surface failed: {(code, output, error)!r}")
    code, output, error = capture([str(binary), "action", "rpc", "status"], env)
    if code != 1 or output or "Could not reach the Spool daemon" not in error:
        raise AssertionError(f"daemon-missing rpc surface failed: {(code, output, error)!r}")


def rpc_matrix(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "RPC matrix daemon")
        calls = [
            ("status", None),
            ("focus", None),
            ("focus", {"direction": "right"}),
            ("focus", {"direction": "diagonal"}),
            ("reconcile", None),
            ("toggle", None),
            ("reconcile", None),
            ("toggle", None),
            ("moveWindow", None),
            ("moveWindow", {"direction": "right"}),
            ("moveWindow", {"direction": "diagonal"}),
            ("floatingMove", None),
            ("floatingMove", {"dx": "24"}),
            ("floatingMove", {"dx": "24", "dy": "NaN"}),
            ("floatingMove", {"dx": "24", "dy": "inf"}),
            ("floatingMove", {"dx": "24", "dy": "-13"}),
            ("resizeWindow", None),
            ("resizeWindow", {"direction": "left"}),
            ("resizeWindow", {"direction": "diagonal"}),
            ("toggleFloating", None),
            ("swap", None),
            ("swap", {"direction": "left"}),
            ("swap", {"direction": "diagonal"}),
            ("swap", {"containerA": "t:1", "containerB": "t:2"}),
            ("swap", {"containerA": "t:1"}),
            ("swap", {"containerA": "not-a-container", "containerB": "t:2"}),
            ("layout", None),
            ("layout", {"operation": "swap", "direction": "diagonal"}),
            ("layout", {"operation": "swap", "direction": "left"}),
            ("layout", {"operation": "insert", "windowId": "42", "slot": "0"}),
            ("layout", {"operation": "insert", "edge": "first"}),
            ("layout", {"operation": "insert", "windowId": "not-a-window", "slot": "0"}),
            ("layout", {"operation": "profileSet", "slot": "0", "ratio": "0.4"}),
            ("layout", {"operation": "profileSet", "slot": "0", "ratio": "1"}),
            ("layout", {"operation": "reset"}),
            ("layout", {"operation": "undoReset"}),
            ("rescue", None),
            ("retile", {"direction": "left"}),
            ("status", None),
        ]
        methods = set()
        for index, (method, params) in enumerate(calls):
            response = rpc(socket_path, method, f"matrix-{index}", params=params)
            methods.add(method)
            if not isinstance(response.get("success"), bool):
                raise AssertionError(f"RPC matrix response missing success for {method}: {response!r}")
            if response["success"] is False and not response.get("error"):
                raise AssertionError(f"RPC matrix failure missing error for {method}: {response!r}")
        expected = {method for method, _ in calls}
        if methods != expected:
            raise AssertionError(f"RPC matrix missed methods: {expected - methods}")
        quit_response = rpc(socket_path, "quit", "matrix-quit", timeout=30)
        assert quit_response["success"] is True
        wait_exit(daemon, 0)
        assert not socket_path.exists()
    finally:
        terminate(daemon)


def rust_engine_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "Rust engine daemon")
        status = rpc(socket_path, "status", "engine-status")
        assert status["success"] is True
        assert status["data"]["tilingEnabled"] is True
        assert status["data"]["managedWindows"] == "0"

        rescue = rpc(socket_path, "rescue", "engine-rescue")
        assert rescue == {
            "id": "engine-rescue",
            "success": True,
            "data": {
                "status": "rescued",
                "scanned": 0,
                "offscreen": 0,
                "moved": 0,
                "unreadable": 0,
            },
        }
        rescue_cli = run([str(binary), "rescue"], env=env)
        assert "Nothing to rescue" in rescue_cli.stdout

        ran = rpc(socket_path, "reconcile", "engine-reconcile-ran")
        assert ran == {
            "id": "engine-reconcile-ran",
            "success": True,
            "data": {"status": "ran"},
        }

        paused = rpc(socket_path, "toggle", "engine-toggle-off")
        assert paused == {
            "id": "engine-toggle-off",
            "success": True,
            "data": {"tiling": False},
        }
        disabled = rpc(socket_path, "reconcile", "engine-reconcile-disabled")
        assert disabled == {
            "id": "engine-reconcile-disabled",
            "success": True,
            "data": {"status": "disabled"},
        }
        enabled = rpc(socket_path, "toggle", "engine-toggle-on")
        assert enabled["success"] is True and enabled["data"] == {"tiling": True}

        for fullscreen_method in (
            "enterFullscreen",
            "exitFullscreen",
            "toggleFullscreen",
        ):
            fullscreen = rpc(
                socket_path,
                fullscreen_method,
                f"engine-{fullscreen_method}",
            )
            assert fullscreen == {
                "id": f"engine-{fullscreen_method}",
                "success": True,
                "data": {"outcome": "unsupported"},
            }, fullscreen

        no_focus_swap = rpc(
            socket_path,
            "layout",
            "engine-layout-swap",
            params={"operation": "swap", "direction": "left"},
        )
        assert no_focus_swap["success"] is True
        assert no_focus_swap["data"] == {"outcome": "noFocusedContainer"}

        unknown_insert = rpc(
            socket_path,
            "layout",
            "engine-layout-insert",
            params={"operation": "insert", "windowId": "42", "slot": "0"},
        )
        assert unknown_insert["success"] is False
        assert unknown_insert["error"] == "window #42 is not a known logical window"

        invalid = rpc(
            socket_path,
            "layout",
            "engine-layout-invalid",
            params={"operation": "swap", "direction": "diagonal"},
        )
        assert invalid["success"] is False
        assert invalid["error"] == (
            "Layout requires a valid swap, insert, profileSet, reset, or undoReset request"
        )
        missing = rpc(socket_path, "layout", "engine-layout-missing")
        assert missing["success"] is False
        assert missing["error"] == (
            "Layout requires a valid swap, insert, profileSet, reset, or undoReset request"
        )

        no_neighbour = rpc(
            socket_path,
            "swap",
            "engine-swap-no-neighbour",
            params={"direction": "left"},
        )
        assert no_neighbour == {
            "id": "engine-swap-no-neighbour",
            "success": True,
            "data": {"outcome": "noFocusedContainer"},
        }
        missing_swap = rpc(socket_path, "swap", "engine-swap-missing")
        assert missing_swap["success"] is False
        assert missing_swap["error"] == (
            "Swap requires exactly one of 'direction' or paired "
            "'containerA'/'containerB' parameters"
        )

        toggle_cli = run([str(binary), "daemon", "toggle"], env=env)
        assert "✅ Tiling state toggled: Paused" in toggle_cli.stdout
        assert rpc(socket_path, "quit", "engine-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def rust_queued_reconcile(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    env["SPOOL_E2E_QUEUE_RECONCILE"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "queued-reconcile daemon")
        queued = rpc(socket_path, "reconcile", "engine-reconcile-queued")
        assert queued == {
            "id": "engine-reconcile-queued",
            "success": True,
            "data": {"status": "queued"},
        }
        queued_cli = run([str(binary), "action", "reconcile"], env=env)
        assert "⏳ Reconcile queued until layout gates open." in queued_cli.stdout
        assert rpc(socket_path, "quit", "queued-reconcile-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def rust_focus_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    profile_path = root / "profiles.json"
    env = isolated_home_env(root)
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_PROFILE_PATH"] = str(profile_path)
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    env["SPOOL_E2E_FOCUS_TREE"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "Rust focus daemon")
        status = rpc(socket_path, "status", "focus-status")
        assert status["success"] is True
        assert status["data"]["managedWindows"] == "3"
        assert status["data"]["tiledWindows"] == "3"
        assert status["data"]["focusedWindowID"] == "1"

        sequence = (
            ("right", "2"),
            ("down", "3"),
            ("first", "1"),
            ("last", "3"),
            ("prev", "2"),
            ("next", "3"),
            ("left", "1"),
            ("floating", "1"),
            ("tiling", "1"),
        )
        for index, (direction, expected) in enumerate(sequence):
            response = rpc(
                socket_path,
                "focus",
                f"focus-{index}",
                params={"direction": direction},
            )
            assert response["success"] is True, response
            assert response["data"] == {"focusedWindow": expected}, response

        missing = rpc(socket_path, "focus", "focus-missing")
        assert missing["success"] is True
        assert missing["data"] == {"focusedWindow": "2"}

        invalid = rpc(
            socket_path,
            "focus",
            "focus-invalid",
            params={"direction": "diagonal"},
        )
        assert invalid == {
            "id": "focus-invalid",
            "success": False,
            "error": "Unknown focus direction 'diagonal'",
        }

        for index, direction in enumerate(("parent", "child")):
            removed = rpc(
                socket_path,
                "focus",
                f"focus-removed-{index}",
                params={"direction": direction},
            )
            assert removed == {
                "id": f"focus-removed-{index}",
                "success": False,
                "error": f"Unknown focus direction '{direction}'",
            }

        cli = run([str(binary), "action", "focus", "right"], env=env)
        assert "✅ Focus shifted right. Current focused window: #2" in cli.stdout
        no_neighbour = rpc(
            socket_path,
            "layout",
            "swap-no-neighbour",
            params={"operation": "swap", "direction": "right"},
        )
        assert no_neighbour == {
            "id": "swap-no-neighbour",
            "success": True,
            "data": {"outcome": "noNeighbour"},
        }
        swapped = rpc(
            socket_path,
            "layout",
            "swap-direction",
            params={"operation": "swap", "direction": "left"},
        )
        assert swapped["id"] == "swap-direction"
        assert swapped["success"] is True
        assert swapped["data"]["status"] == "swapped"
        assert swapped["data"]["containerA"].startswith("t:")
        assert swapped["data"]["containerB"].startswith("t:")

        inserted = rpc(
            socket_path,
            "layout",
            "insert-exact",
            params={"operation": "insert", "windowId": "3", "slot": "0"},
        )
        assert inserted == {
            "id": "insert-exact",
            "success": True,
            "data": {"status": "inserted", "slot": 0},
        }
        inserted_cli = run([str(binary), "action", "layout", "insert", "3", "0"], env=env)
        assert "✅ Inserted window #3 at slot 0." in inserted_cli.stdout
        unknown_code, unknown_output, unknown_error = capture(
            [str(binary), "action", "layout", "insert", "999", "0"], env
        )
        assert unknown_code == 1 and not unknown_error
        assert "not a known logical window" in unknown_output
        invalid_code, invalid_output, invalid_error = capture(
            [str(binary), "action", "layout", "insert", "3", "99"], env
        )
        assert invalid_code == 1 and not invalid_error
        assert "invalidSlot" in invalid_output

        profile_tree = rpc(socket_path, "tree", "profile-tree-before")
        space_id = profile_tree["data"]["spaces"][0]["spaceId"]
        invalid_ratio = rpc(
            socket_path,
            "layout",
            "profile-invalid-ratio",
            params={"operation": "profileSet", "slot": "0", "ratio": "1"},
        )
        assert invalid_ratio["success"] is False
        assert not profile_path.exists(), "invalid ratio must not create profile state"
        invalid_cli_code, invalid_cli_output, invalid_cli_error = capture(
            [str(binary), "action", "layout", "profile", "set", "0", "NaN"], env
        )
        assert invalid_cli_code == 1 and not invalid_cli_error
        assert "Invalid ratio" in invalid_cli_output
        assert not profile_path.exists(), "invalid CLI ratio must not write profile state"

        profile_set = run(
            [str(binary), "action", "layout", "profile", "set", "0", "0.25"], env=env
        )
        assert "Set slot 0 ratio to 0.25" in profile_set.stdout
        assert read_profile_ratios(profile_path, space_id) == [
            0.25,
            0.6180339887498949,
        ]

        reset = run([str(binary), "action", "layout", "reset"], env=env)
        assert "Reset the current Space Slot Profile" in reset.stdout
        assert read_profile_ratios(profile_path, space_id) == [
            0.6180339887498949,
            0.6180339887498949,
        ]
        undo = run([str(binary), "action", "layout", "undoReset"], env=env)
        assert "Restored the Slot Profile" in undo.stdout
        assert read_profile_ratios(profile_path, space_id) == [
            0.25,
            0.6180339887498949,
        ]

        profile_set_again = run(
            [str(binary), "action", "layout", "profile", "set", "0", "0.4"], env=env
        )
        assert profile_set_again.returncode == 0
        assert read_profile_ratios(profile_path, space_id) == [
            0.4,
            0.6180339887498949,
        ]
        invalidated_code, invalidated_output, invalidated_error = capture(
            [str(binary), "action", "layout", "undoReset"], env
        )
        assert invalidated_code == 1 and not invalidated_error
        assert "noResetSnapshot" in invalidated_output

        tree = rpc(socket_path, "tree", "tree-focus")
        assert tree["success"] is True

        def leaf_container_ids(node):
            if node["kind"] == "leaf":
                return [node["containerId"]]
            return [
                container_id
                for child in node["children"]
                for container_id in leaf_container_ids(child)
            ]

        leaves = leaf_container_ids(tree["data"]["spaces"][0]["tree"])
        explicit = rpc(
            socket_path,
            "swap",
            "swap-explicit",
            params={"containerA": leaves[0], "containerB": leaves[1]},
        )
        assert explicit == {
            "id": "swap-explicit",
            "success": True,
            "data": {
                "status": "swapped",
                "containerA": leaves[0],
                "containerB": leaves[1],
            },
        }
        same_container = rpc(
            socket_path,
            "swap",
            "swap-same-container",
            params={"containerA": leaves[0], "containerB": leaves[0]},
        )
        assert same_container == {
            "id": "swap-same-container",
            "success": True,
            "data": {"outcome": "sameContainer"},
        }
        missing_container = rpc(
            socket_path,
            "swap",
            "swap-missing-container",
            params={"containerA": "t:18446744073709551615", "containerB": leaves[0]},
        )
        assert missing_container == {
            "id": "swap-missing-container",
            "success": True,
            "data": {"outcome": "notFound"},
        }

        assert read_profile_ratios(profile_path, space_id) == [
            0.4,
            0.6180339887498949,
        ], "swap/insert/container operations must not clear the profile"

        assert rpc(socket_path, "quit", "focus-quit")["success"] is True
        wait_exit(daemon, 0)
        daemon = spawn([str(binary), "run"], env, root / "daemon-restarted.out")
        wait_until(lambda: is_live(socket_path), "restarted profile daemon")
        restarted_tree = rpc(socket_path, "tree", "profile-tree-restarted")
        restarted_space = restarted_tree["data"]["spaces"][0]["spaceId"]
        assert read_profile_ratios(profile_path, restarted_space) == [
            0.4,
            0.6180339887498949,
        ]
        undo_after_restart = rpc(
            socket_path,
            "layout",
            "profile-undo-after-restart",
            params={"operation": "undoReset"},
        )
        assert undo_after_restart == {
            "id": "profile-undo-after-restart",
            "success": True,
            "data": {"outcome": "noResetSnapshot"},
        }
        assert rpc(socket_path, "quit", "focus-restarted-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def rust_floating_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "config.toml")
    env["SPOOL_E2E_FLOATING_TREE"] = "1"
    env["SPOOL_E2E_FLOATING_GEOMETRY"] = "applied,refused,applied,applied,applied,applied"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), "Rust floating daemon")
        status = rpc(socket_path, "status", "floating-status")
        assert status["success"] is True
        assert status["data"]["managedWindows"] == "4"
        assert status["data"]["tiledWindows"] == "2"
        assert status["data"]["floatingWindows"] == "2"
        assert status["data"]["focusedWindowID"] == "102"

        focused = rpc(
            socket_path,
            "focus",
            "floating-focus",
            params={"direction": "floating"},
        )
        assert focused["success"] is True
        assert focused["data"] == {"focusedWindow": "4"}

        for method, identity, expected in (
            ("moveWindow", "floating-move-applied", "applied"),
            ("moveWindow", "floating-move-refused", "refused"),
            ("resizeWindow", "floating-resize-applied", "applied"),
        ):
            response = rpc(
                socket_path,
                method,
                identity,
                params={"direction": "right"},
            )
            assert response == {
                "id": identity,
                "success": True,
                "data": {"outcome": expected},
            }, response

        invalid = rpc(
            socket_path,
            "moveWindow",
            "floating-move-invalid",
            params={"direction": "diagonal"},
        )
        assert invalid == {
            "id": "floating-move-invalid",
            "success": False,
            "error": "Unknown move direction 'diagonal'",
        }

        floating_move = rpc(
            socket_path,
            "floatingMove",
            "floating-pixel-move-applied",
            params={"dx": "24", "dy": "-13"},
        )
        assert floating_move == {
            "id": "floating-pixel-move-applied",
            "success": True,
            "data": {"outcome": "applied"},
        }
        invalid_floating_move = rpc(
            socket_path,
            "floatingMove",
            "floating-pixel-move-invalid",
            params={"dx": "24"},
        )
        assert invalid_floating_move["success"] is False
        assert "dx" in invalid_floating_move["error"] or "floatingMove" in invalid_floating_move["error"]

        to_tiled = rpc(socket_path, "toggleFloating", "floating-toggle-tiled")
        assert to_tiled == {
            "id": "floating-toggle-tiled",
            "success": True,
            "data": {"layer": "tiled"},
        }
        to_floating = rpc(socket_path, "toggleFloating", "floating-toggle-floating")
        assert to_floating == {
            "id": "floating-toggle-floating",
            "success": True,
            "data": {"layer": "floating"},
        }

        floating_cli = run(
            [str(binary), "action", "floating", "move", "--dx", "24", "--dy", "-13"], env=env
        )
        assert "↔️  Floating move: applied" in floating_cli.stdout
        cli = run([str(binary), "action", "move", "right"], env=env)
        assert "↔️  Move right: applied" in cli.stdout
        resize_cli = run([str(binary), "action", "resize", "down"], env=env)
        assert "⤢  Resize down: noFloatingFocus" in resize_cli.stdout
        floating_cli = run([str(binary), "action", "toggleFloating"], env=env)
        assert "✅ Focused window is now tiled." in floating_cli.stdout

        final_status = rpc(socket_path, "status", "floating-status-final")
        assert final_status["data"]["managedWindows"] == "4"
        assert rpc(socket_path, "quit", "floating-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def config_surface(binary: Path, root: Path) -> None:
    home = root / "config-home"
    home.mkdir()
    config_path = home / ".config/spool/config.toml"
    dead_socket = root / "daemon-not-running.sock"
    env = os.environ.copy()
    env["HOME"] = str(home)
    env["CFFIXED_USER_HOME"] = str(home)
    env["SPOOL_SOCKET_PATH"] = str(dead_socket)
    default_path = ROOT / "crates/spool-config/resources/default.toml"

    def check(args: list[str], expected_code: int, stdout: str | None = None) -> tuple[int, str, str]:
        result = capture([str(binary), *args], env)
        code, output, error = result
        if code != expected_code:
            raise AssertionError(f"config command {args} exited {code}, expected {expected_code}: {result!r}")
        if stdout is not None and stdout not in output:
            raise AssertionError(f"config command {args} missing {stdout!r}: {output!r}")
        if is_live(dead_socket):
            raise AssertionError(f"config command {args} unexpectedly connected to a daemon")
        return result

    path_result = check(["config", "path"], 0)
    # `config path` names the selected file and, since the TOML/YAML front-ends
    # landed, the format it was selected as. The file line stays the first one
    # so scripts that read it with `head -1` keep working.
    path_lines = path_result[1].strip().splitlines()
    if not path_lines or path_lines[0] != str(config_path):
        raise AssertionError(f"config path mismatch: {path_result!r}")
    if path_lines[1:] != ["format: toml"]:
        raise AssertionError(f"config path format line mismatch: {path_result!r}")
    missing_check = check(["config", "check"], 1)
    if "no config file" not in missing_check[2]:
        raise AssertionError(f"config check missing-file diagnostic mismatch: {missing_check!r}")
    show_result = check(["config", "show"], 0)
    if show_result[1].encode() != default_path.read_bytes():
        raise AssertionError("config show did not print the bundled default byte-for-byte")
    check(["config"], 1)
    check(["config", "unknown"], 1)
    if config_path.exists():
        raise AssertionError("read-only config commands must not create config.toml")

    config_path.parent.mkdir(parents=True)
    config_path.write_text("containerPadding = 21\n")
    check(["config", "check"], 0, "ok")
    if config_path.read_text() != "containerPadding = 21\n":
        raise AssertionError("config check rewrote a valid file")

    for label, source in (
        ("type error", 'containerPadding = "wide"\n'),
        ("syntax error", "containerPadding = = 3\n"),
        ("binding error", 'keys = [ { chord = "cmd+alt+h", action = "retile" } ]\n'),
    ):
        config_path.write_text(source)
        result = check(["config", "check"], 1)
        if "spool:" not in result[2]:
            raise AssertionError(f"config {label} did not report a diagnostic: {result!r}")
        if config_path.read_text() != source:
            raise AssertionError(f"config check rewrote an invalid file during {label}")

    original = "containerPadding = 99\n"
    config_path.write_text(original)
    reset = check(["config", "reset"], 0, "Restart the daemon")
    backup = Path(str(config_path) + ".bak").read_bytes()
    written = config_path.read_bytes()
    if reset[1].count("Reset") != 1:
        raise AssertionError(f"config reset output mismatch: {reset!r}")
    if backup.decode() != original:
        raise AssertionError("config reset did not back up the original bytes")
    if written != default_path.read_bytes():
        raise AssertionError("config reset did not write the bundled default byte-for-byte")
    check(["config", "check"], 0, "ok")
    bundled_keys = sum(
        1 for line in default_path.read_text().splitlines() if "{ chord =" in line
    )
    effective = check(["config", "effective"], 0, f"keys: {bundled_keys}")
    for removed in ("alt+p ", "alt+c ", "alt+v ", "alt+t "):
        if removed in effective[1]:
            raise AssertionError(f"obsolete default chord remained active: {removed!r}")


def deterministic_standin_slices() -> None:
    """Exercise the three-state, stand-in port and worker slices without Apple APIs.

    Real ScreenCaptureKit and NSWindow evidence belongs to `./scripts/test-system`;
    these commands are deterministic and therefore allowed in the default E2E lane.
    """
    run(["cargo", "test", "-p", "spool-domain", "layout::tests"])
    run(["cargo", "test", "-p", "spool-daemon", "snapshot_worker::tests"])
    run(["cargo", "test", "-p", "spool-daemon", "standin_host::tests"])
    run(["cargo", "test", "-p", "spool-domain", "drag::tests"])
    run(["cargo", "test", "-p", "spool-domain", "overlay::tests"])
    run([
        "cargo",
        "test",
        "-p",
        "spool-daemon",
        "engine_host::tests::layer_order_drives_real_drag_source_and_success_swaps_once",
    ])
    run([
        "cargo",
        "test",
        "-p",
        "spool-daemon",
        "engine_host::tests::split_handle_drag_changes_only_the_adjacent_ratio",
    ])
    run(["cargo", "test", "-p", "spool-domain", "restore::tests"])
    run(["cargo", "test", "-p", "spool-daemon", "engine_host::tests"])


def deterministic_hotkey_slices() -> None:
    """Exercise TOML configuration, exact action routing, and tap fallback wiring.

    Real CGEventTap creation, event consumption, re-enable, and daemon-only
    operation belong to `./scripts/test-system`.
    """
    run(["cargo", "test", "-p", "spool-daemon", "hotkey_router::tests"])
    run(["cargo", "test", "-p", "spool-platform", "hotkeys::tests"])


def main() -> int:
    print("Building final Swift App and Rust spool product pair...")
    run(["./scripts/build"])
    binary = STAGE / "spool"
    app_binary = STAGE / "SpoolApp"
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise AssertionError("scripts/build did not stage the Rust spool executable")
    if not app_binary.is_file() or not os.access(app_binary, os.X_OK):
        raise AssertionError("scripts/build did not stage the Swift SpoolApp executable")

    with tempfile.TemporaryDirectory(prefix="spool-e2e-", dir="/tmp") as temp:
        root = Path(temp)
        directories = {
            name: root / name
            for name in (
                "lifecycle",
                "quit-disconnect",
                "sigkill",
                "signal",
                "lock",
                "app",
                "app-exit-owned",
                "app-exit-external",
                "app-menu",
                "app-timeout",
                "app-stage-manager",
                "config",
                "commands",
                "engine",
                "queued",
                "focus",
                "floating",
                "rpc-matrix",
                "stage-manager",
            )
        }
        for directory in directories.values():
            directory.mkdir()

        print("Rust lifecycle status/quit/second-instance: ok")
        lifecycle_round_trip(binary, directories["lifecycle"])
        print("Rust quit cleanup survives a disconnected client: ok")
        quit_survives_client_disconnect(binary, directories["quit-disconnect"])
        print("SIGKILL stale-socket recovery: ok")
        sigkill_recovery(binary, directories["sigkill"])
        print("SIGTERM graceful restore and exactly-once shutdown: ok")
        signal_shutdown(binary, directories["signal"])
        print("Rust daemon instance lock: ok")
        instance_lock(binary, directories["lock"])
        print("Real SpoolApp auto-launch/status/quit: ok")
        real_app_autolaunch(directories["app"])
        print("Real SpoolApp exit IPC-quits only its owned daemon: ok")
        real_app_exit_owned_daemon_over_ipc(directories["app-exit-owned"])
        print("Real SpoolApp exit preserves an external daemon: ok")
        real_app_exit_preserves_external_daemon(directories["app-exit-external"])
        print("Real SpoolApp menu actions and App-visible RPC methods: ok")
        real_app_menu_all_actions(directories["app-menu"])
        print("Real SpoolApp three-second status timeout: ok")
        real_app_status_timeout(directories["app-timeout"])
        print("Real SpoolApp Stage Manager pause/status recovery over IPC: ok")
        real_app_stage_manager_status(directories["app-stage-manager"])
        print("Rust CLI command text and UDS request shapes: ok")
        command_surface(binary, directories["commands"])
        print("Rust CLI help/version/argument/rpc surfaces: ok")
        cli_surface(binary, directories["commands"])
        print("RPC methods plus unknown method over real Rust UDS: ok")
        rpc_matrix(binary, directories["rpc-matrix"])
        print("Rust daemon/CLI Stage Manager pause and command rejection over UDS: ok")
        rust_stage_manager_pause(binary, directories["stage-manager"])
        print("Rust daemon reconcile/toggle/layout engine RPC over UDS: ok")
        rust_engine_uds_round_trip(binary, directories["engine"])
        print("Rust focus CLI/RPC text, direction graph, and focus state: ok")
        rust_focus_uds_round_trip(binary, directories["focus"])
        print("Rust floating RPC/CLI stack, transfer, and accepted outcomes: ok")
        rust_floating_uds_round_trip(binary, directories["floating"])
        print("Rust daemon reconcile queued behind closed gate: ok")
        rust_queued_reconcile(binary, directories["queued"])
        print("Rust TOML config command surface without a daemon: ok")
        config_surface(binary, directories["config"])
        print("Deterministic drag/swap/split-handle/three-state slices: ok")
        deterministic_standin_slices()
        print("Deterministic TOML-to-hotkey command and tap fallback slices: ok")
        deterministic_hotkey_slices()

    print("Rust-only lifecycle E2E checks passed.")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"E2E failed: {error}", file=sys.stderr)
        raise
