#!/usr/bin/env python3
"""Sequential migration-variant lifecycle E2E with isolated sockets."""
from __future__ import annotations

import hashlib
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
RUST_STAGE = ROOT / ".build/daemon-variants/rust"
SWIFT_STAGE = ROOT / ".build/daemon-variants/swift"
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


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def read_log(path: Path) -> str:
    try:
        return path.read_text()
    except FileNotFoundError:
        return ""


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
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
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
        assert status["data"]["managedWindows"] == "0"
        assert status["data"]["tilingEnabled"] is True
        config_path = root / "init.lua"
        if not config_path.exists():
            raise AssertionError("the Rust daemon did not create its bundled init.lua")
        if '"configGap":12' not in read_log(log_path):
            raise AssertionError("the Rust daemon did not load the shared LayoutConfig value")

        status_cli = run([str(binary), "status"], env=env)
        assert "Daemon State (via Local IPC):      🟢 Active" in status_cli.stdout
        assert "Managed Windows: 0" in status_cli.stdout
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
        assert not socket_path.exists(), "quit must remove the socket"
        assert_log_stages(log_path)
        text = read_log(log_path)
        assert text.index('"stage":"shutdown_restore_started"') < text.index(
            '"stage":"shutdown_restore_completed"'
        ) < text.rindex('"stage":"rpc_answered"') < text.index('"stage":"stopped"')
    finally:
        terminate(daemon)


def sigkill_recovery(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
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
        quit_cli = run([str(binary), "quit"], env=env)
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
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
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


def shared_instance_lock(rust_binary: Path, swift_binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    rust = spawn([str(rust_binary), "run"], env, root / "rust-holder.out")
    try:
        wait_until(lambda: is_live(socket_path), "Rust lock holder")
        swift_contender = subprocess.run(
            [str(swift_binary), "run"],
            cwd=ROOT,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=TIMEOUT,
        )
        assert swift_contender.returncode != 0, "Swift daemon ignored the Rust-held shared lock"
        assert rpc(socket_path, "quit", "lock-holder-quit")["success"] is True
        wait_exit(rust, 0)
    finally:
        terminate(rust)

    # Hold the same lock through the OS API, then prove Rust refuses it. The
    # Swift unit suite separately proves DaemonInstanceLock uses this exact path.
    lock_path = Path(str(socket_path) + ".lock")
    fd = os.open(lock_path, os.O_CREAT | os.O_RDWR, 0o600)
    try:
        import fcntl
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        contender = subprocess.run(
            [str(rust_binary), "run"],
            cwd=ROOT,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            timeout=TIMEOUT,
        )
        assert contender.returncode != 0, "Rust daemon ignored an externally held shared lock"
    finally:
        os.close(fd)


def real_app_autolaunch(root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    app = spawn([str(RUST_STAGE / "SpoolApp")], env, root / "SpoolApp.out")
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




def read_json_lines(path: Path) -> list[dict]:
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def real_app_menu_all_actions(root: Path) -> None:
    """Drive every real App menu action and all 11 RPCs over the staged Rust UDS."""
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    report_path = root / "app-report.jsonl"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_FLOATING_TREE"] = "1"
    env["SPOOL_E2E_APP_SCENARIO"] = "menu-all"
    env["SPOOL_E2E_APP_REPORT"] = str(report_path)
    app = spawn([str(RUST_STAGE / "SpoolApp")], env, root / "SpoolApp.out")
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
            "Focus Parent (Wrap Bubble)",
            "Focus Child",
            "Focus Floating Window",
            "Focus Tiling Window",
            "Toggle Floating",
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
            "toggleFloating",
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
                    if not chunks:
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
    app = spawn([str(RUST_STAGE / "SpoolApp")], env, root / "SpoolApp.out")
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

    thread = threading.Thread(target=serve, daemon=True)
    thread.start()
    if not ready.wait(TIMEOUT):
        raise AssertionError("fake UDS server did not bind")
    result = capture([str(binary), *args], env)
    thread.join(timeout=TIMEOUT)
    if thread.is_alive():
        raise AssertionError("fake UDS server did not finish")
    socket_path.unlink(missing_ok=True)
    return result, captured


def command_parity(rust_binary: Path, swift_binary: Path, root: Path) -> None:
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(root / "fake.sock")
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    def parity(label: str, args: list[str], data: dict) -> None:
        swift, swift_request = fake_rpc_round_trip(swift_binary, args, env, data)
        rust, rust_request = fake_rpc_round_trip(rust_binary, args, env, data)
        if rust != swift:
            raise AssertionError(
                f"{label} CLI parity mismatch:\nSwift={swift!r}\nRust={rust!r}"
            )
        swift_shape = {key: value for key, value in swift_request.items() if key != "id"}
        rust_shape = {key: value for key, value in rust_request.items() if key != "id"}
        if rust_shape != swift_shape:
            raise AssertionError(
                f"{label} UDS request parity mismatch:\nSwift={swift_shape!r}\nRust={rust_shape!r}"
            )

    parity(
        "rescue complete",
        ["rescue"],
        {"status": "rescued", "scanned": 4, "offscreen": 4, "moved": 4, "unreadable": 0},
    )
    parity(
        "rescue partial",
        ["rescue"],
        {"status": "rescued", "scanned": 4, "offscreen": 4, "moved": 3, "unreadable": 0},
    )
    parity(
        "rescue unreadable",
        ["rescue"],
        {"status": "rescued", "scanned": 3, "offscreen": 0, "moved": 0, "unreadable": 3},
    )
    parity(
        "rescue empty",
        ["rescue"],
        {"status": "rescued", "scanned": 2, "offscreen": 0, "moved": 0, "unreadable": 0},
    )
    parity("quit restored", ["quit"], {"status": "shutting_down", "unrestored": 0})
    parity("quit incomplete", ["quit"], {"status": "shutting_down", "unrestored": 2})
    parity("reconcile ran", ["reconcile"], {"status": "ran"})
    parity("reconcile queued", ["reconcile"], {"status": "queued"})
    parity("reconcile disabled", ["reconcile"], {"status": "disabled"})
    parity("toggle enabled", ["toggle"], {"tiling": True})
    parity("toggle paused", ["toggle"], {"tiling": False})
    parity(
        "layout changed",
        ["layout", "horizontal"],
        {"status": "changed", "orientation": "horizontal"},
    )
    parity(
        "layout unchanged",
        ["layout", "vertical"],
        {"status": "unchanged", "orientation": "vertical"},
    )
    for direction in (
        "left",
        "right",
        "up",
        "down",
        "parent",
        "child",
        "next",
        "prev",
        "floating",
        "tiling",
    ):
        parity(
            f"focus {direction}",
            ["focus", direction],
            {"focusedWindow": "42"},
        )
    parity(
        "swap direction",
        ["swap", "right"],
        {"status": "swapped", "windowA": "101", "windowB": "102"},
    )
    parity("swap no neighbour", ["swap", "left"], {"outcome": "noNeighbour"})
    parity("swap explicit", ["swap", "101", "102"], {"status": "swapped"})

    for outcome in ("applied", "refused", "clamped(Rect(x: 1.0, y: 2.0, w: 300.0, h: 200.0))", "noFloatingFocus"):
        parity(
            f"move outcome {outcome}",
            ["move", "right"],
            {"outcome": outcome},
        )
        parity(
            f"resize outcome {outcome}",
            ["resize", "left"],
            {"outcome": outcome},
        )
    parity("toggle floating tiled", ["toggleFloating"], {"layer": "tiled"})
    parity("toggle floating floating", ["toggleFloating"], {"layer": "floating"})
    parity("toggle floating none", ["toggleFloating"], {"layer": "none"})
    parity("toggle floating unknown", ["toggleFloating"], {"layer": "future"})

    # Argument failures are decided before touching UDS transport.
    for args in (
        ["layout"],
        ["layout", "diagonal"],
        ["layout", "horizontal", "extra"],
        ["focus"],
        ["swap"],
        ["swap", "diagonal"],
        ["swap", "4200123"],
        ["move"],
        ["resize"],
    ):
        swift = capture([str(swift_binary), *args], env)
        rust = capture([str(rust_binary), *args], env)
        if rust != swift:
            raise AssertionError(f"layout argument parity mismatch for {args}: {swift!r} != {rust!r}")

    # The fake server above still answers success, so exercise the missing
    # count branch with an otherwise successful but incomplete payload.
    missing_swift, _ = fake_rpc_round_trip(swift_binary, ["rescue"], env, {})
    missing_rust, _ = fake_rpc_round_trip(rust_binary, ["rescue"], env, {})
    if missing_rust != missing_swift:
        raise AssertionError(
            f"rescue missing-payload parity mismatch: {missing_swift!r} != {missing_rust!r}"
        )

    dead_env = env.copy()
    dead_env["SPOOL_SOCKET_PATH"] = str(root / "not-running.sock")
    for args in (
        ["reconcile"],
        ["toggle"],
        ["toggleFloating"],
        ["layout", "horizontal"],
        ["focus", "right"],
        ["focus", "floating"],
        ["focus", "tiling"],
        ["swap", "left"],
        ["swap", "101", "102"],
        ["move", "right"],
        ["resize", "down"],
        ["rescue"],
        ["quit"],
    ):
        swift = capture([str(swift_binary), *args], dead_env)
        rust = capture([str(rust_binary), *args], dead_env)
        if rust != swift:
            raise AssertionError(
                f"daemon-not-running parity mismatch for {args}: {swift!r} != {rust!r}"
            )



def cli_surface_parity(rust_binary: Path, swift_binary: Path, root: Path) -> None:
    """Compare every non-daemon CLI surface that is not covered by command_parity."""
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(root / "not-running.sock")
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"

    def exact(label: str, args: list[str]) -> None:
        swift = capture([str(swift_binary), *args], env)
        rust = capture([str(rust_binary), *args], env)
        if rust != swift:
            raise AssertionError(f"{label} CLI surface mismatch:\nSwift={swift!r}\nRust={rust!r}")

    for args in (
        ["--help"],
        ["-h"],
        ["help"],
        ["--version"],
        ["-v"],
        ["version"],
        ["retile"],
        ["rpc"],
        ["config"],
        ["config", "unknown"],
        ["config", "path", "extra"],
        ["config", "check", "extra"],
        ["config", "reset", "extra"],
        ["config", "show", "extra"],
        ["focus", "right", "extra"],
        ["move", "right", "extra"],
        ["resize", "right", "extra"],
        ["swap", "left", "extra", "ignored"],
        ["layout", "horizontal", "extra"],
    ):
        exact("argument/help", args)

    # `rpc` prints the raw response envelope and must preserve nested JSON types.
    response_data = {
        "nested": [1, True, "value", None],
        "object": {"ok": True, "count": 2},
    }
    for args in (
        ["rpc", "status"],
        ["rpc", "focus", "direction:left"],
        ["rpc", "status", "malformed", "direction:left:right"],
        ["rpc", "status", "direction:left", "direction:right"],
    ):
        swift, swift_request = fake_rpc_round_trip(swift_binary, args, env, response_data)
        rust, rust_request = fake_rpc_round_trip(rust_binary, args, env, response_data)
        if swift[0] != rust[0] or swift[2] != rust[2]:
            raise AssertionError(f"rpc exit/stderr mismatch for {args}: {swift!r} != {rust!r}")
        try:
            swift_json = json.loads(swift[1])
            rust_json = json.loads(rust[1])
        except json.JSONDecodeError as error:
            raise AssertionError(f"rpc did not print one JSON response for {args}: {swift!r} != {rust!r}") from error
        swift_json.pop("id", None)
        rust_json.pop("id", None)
        if swift_json != rust_json:
            raise AssertionError(f"rpc stdout mismatch for {args}: {swift!r} != {rust!r}")
        swift_shape = {key: value for key, value in swift_request.items() if key != "id"}
        rust_shape = {key: value for key, value in rust_request.items() if key != "id"}
        if rust_shape != swift_shape:
            raise AssertionError(
                f"rpc request shape mismatch for {args}: {swift_shape!r} != {rust_shape!r}"
            )

    # Transport failure is a user-visible CLI surface too.
    exact("rpc daemon missing", ["rpc", "status"])
    exact("status daemon missing", ["status"])



def _rpc_matrix_variant(binary: Path, root: Path) -> list[dict]:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_EMPTY_DESKTOP"] = "1"
    daemon = spawn([str(binary), "run"], env, root / "daemon.out")
    try:
        wait_until(lambda: is_live(socket_path), f"{binary.parent.name} daemon socket")
        wait_until(
            lambda: rpc(socket_path, "status", "matrix-ready").get("success") is True,
            f"{binary.parent.name} coordinator readiness",
        )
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
            ("resizeWindow", None),
            ("resizeWindow", {"direction": "left"}),
            ("resizeWindow", {"direction": "diagonal"}),
            ("toggleFloating", None),
            ("swap", None),
            ("swap", {"direction": "left"}),
            ("swap", {"direction": "diagonal"}),
            ("swap", {"windowA": "1", "windowB": "2"}),
            ("swap", {"windowA": "1"}),
            ("swap", {"windowA": "not-a-number", "windowB": "2"}),
            ("layout", None),
            ("layout", {"orientation": "diagonal"}),
            ("layout", {"orientation": "horizontal"}),
            ("rescue", None),
            ("retile", {"direction": "left"}),
            ("status", None),
        ]
        responses = []
        for index, (method, params) in enumerate(calls):
            response = rpc(socket_path, method, f"matrix-{index}", params=params)
            responses.append(
                {
                    "method": method,
                    "success": response.get("success"),
                    "data": response.get("data"),
                    "error": response.get("error"),
                }
            )
        quit_response = rpc(socket_path, "quit", "matrix-quit", timeout=30)
        responses.append(
            {
                "method": "quit",
                "success": quit_response.get("success"),
                "data": quit_response.get("data"),
                "error": quit_response.get("error"),
            }
        )
        wait_exit(daemon, 0)
        assert not socket_path.exists()
        return responses
    finally:
        terminate(daemon)


def rpc_matrix_parity(rust_binary: Path, swift_binary: Path, root: Path) -> None:
    """Run the same 11-method matrix against each real daemon, sequentially."""
    swift_root = root / "swift"
    rust_root = root / "rust"
    swift_root.mkdir()
    rust_root.mkdir()
    swift = _rpc_matrix_variant(swift_binary, swift_root)
    rust = _rpc_matrix_variant(rust_binary, rust_root)
    if rust != swift:
        for index, (swift_response, rust_response) in enumerate(zip(swift, rust, strict=True)):
            if rust_response != swift_response:
                raise AssertionError(
                    f"RPC parity mismatch at matrix item {index}:\n"
                    f"Swift={swift_response!r}\nRust={rust_response!r}"
                )
        raise AssertionError(f"RPC matrix length mismatch: {len(swift)} != {len(rust)}")

    methods = {response["method"] for response in swift}
    expected = {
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
        "toggleFloating",
        "retile",
    }
    if methods != expected:
        raise AssertionError(f"RPC matrix missed methods: {expected - methods}")


def rust_engine_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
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

        unchanged = rpc(
            socket_path,
            "layout",
            "engine-layout",
            params={"orientation": "horizontal"},
        )
        assert unchanged["success"] is True
        assert unchanged["data"] == {"status": "unchanged", "orientation": "horizontal"}

        invalid = rpc(
            socket_path,
            "layout",
            "engine-layout-invalid",
            params={"orientation": "diagonal"},
        )
        assert invalid["success"] is False
        assert invalid["error"] == (
            "Invalid orientation 'diagonal'. Expected 'horizontal' or 'vertical'"
        )
        missing = rpc(socket_path, "layout", "engine-layout-missing")
        assert missing["success"] is False
        assert missing["error"] == (
            "Missing 'orientation' parameter. Expected 'horizontal' or 'vertical'"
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
            "data": {"outcome": "noNeighbour"},
        }
        missing_swap = rpc(socket_path, "swap", "engine-swap-missing")
        assert missing_swap["success"] is False
        assert missing_swap["error"] == (
            "Missing parameters. Try 'swap direction:<left|right|up|down>' or "
            "'swap windowA:<id> windowB:<id>'"
        )

        toggle_cli = run([str(binary), "toggle"], env=env)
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
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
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
        queued_cli = run([str(binary), "reconcile"], env=env)
        assert "⏳ Reconcile queued until layout gates open." in queued_cli.stdout
        assert rpc(socket_path, "quit", "queued-reconcile-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def rust_focus_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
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
            ("parent", "none"),
            ("child", "3"),
            ("prev", "2"),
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

        cli = run([str(binary), "focus", "right"], env=env)
        assert "✅ Focus shifted right. Current focused window: #2" in cli.stdout
        no_neighbour = rpc(
            socket_path,
            "swap",
            "swap-no-neighbour",
            params={"direction": "right"},
        )
        assert no_neighbour == {
            "id": "swap-no-neighbour",
            "success": True,
            "data": {"outcome": "noNeighbour"},
        }
        swapped = rpc(
            socket_path,
            "swap",
            "swap-direction",
            params={"direction": "left"},
        )
        assert swapped == {
            "id": "swap-direction",
            "success": True,
            "data": {"status": "swapped", "windowA": "2", "windowB": "1"},
        }
        explicit = rpc(
            socket_path,
            "swap",
            "swap-explicit",
            params={"windowA": "1", "windowB": "3"},
        )
        assert explicit == {
            "id": "swap-explicit",
            "success": True,
            "data": {"status": "swapped"},
        }

        assert rpc(socket_path, "quit", "focus-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def rust_floating_uds_round_trip(binary: Path, root: Path) -> None:
    socket_path = root / "spool.sock"
    log_path = root / "daemon.log"
    env = os.environ.copy()
    env["SPOOL_SOCKET_PATH"] = str(socket_path)
    env["SPOOL_DAEMON_LOG"] = str(log_path)
    env["SPOOL_CONFIG_PATH"] = str(root / "init.lua")
    env["SPOOL_E2E_FLOATING_TREE"] = "1"
    env["SPOOL_E2E_FLOATING_GEOMETRY"] = "applied,refused,applied,applied"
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
        assert focused["data"] == {"focusedWindow": "102"}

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

        cli = run([str(binary), "move", "right"], env=env)
        assert "↔️  Move right: applied" in cli.stdout
        resize_cli = run([str(binary), "resize", "down"], env=env)
        assert "⤢  Resize down: noFloatingFocus" in resize_cli.stdout
        floating_cli = run([str(binary), "toggleFloating"], env=env)
        assert "✅ Focused window is now tiled." in floating_cli.stdout

        final_status = rpc(socket_path, "status", "floating-status-final")
        assert final_status["data"]["managedWindows"] == "4"
        assert rpc(socket_path, "quit", "floating-quit")["success"] is True
        wait_exit(daemon, 0)
    finally:
        terminate(daemon)


def config_command_parity(rust_binary: Path, swift_binary: Path, root: Path) -> None:
    home = root / "config-home"
    home.mkdir()
    config_path = home / ".config/spool/init.lua"
    dead_socket = root / "daemon-not-running.sock"
    env = os.environ.copy()
    env["HOME"] = str(home)
    env["CFFIXED_USER_HOME"] = str(home)
    env["SPOOL_SOCKET_PATH"] = str(dead_socket)
    default_path = ROOT / "Sources/SpoolLuaConfig/Resources/default.lua"

    def parity(label: str, args: list[str]) -> tuple[int, str, str]:
        swift = capture([str(swift_binary), *args], env)
        rust = capture([str(rust_binary), *args], env)
        if rust != swift:
            raise AssertionError(
                f"config {label} parity mismatch:\nSwift={swift!r}\nRust={rust!r}"
            )
        if is_live(dead_socket):
            raise AssertionError(f"config {label} unexpectedly connected to a daemon")
        return rust

    parity("path", ["config", "path"])
    parity("check missing", ["config", "check"])
    parity("show", ["config", "show"])
    parity("usage", ["config"])
    parity("unknown", ["config", "unknown"])
    if config_path.exists():
        raise AssertionError("read-only config parity commands must not create init.lua")

    config_path.parent.mkdir(parents=True)
    config_path.write_text("gap = 21\n")
    parity("check valid", ["config", "check"])
    if config_path.read_text() != "gap = 21\n":
        raise AssertionError("config check rewrote a valid file")

    for label, source in (
        ("check type error", "gap = 'wide'\n"),
        ("check syntax error", "gap = = 3\n"),
        ("check runtime error", "assert(false, 'boom')\n"),
        ("check budget error", "while true do end\n"),
        ("check binding error", "keys = { { chord = 'cmd+alt+h', action = 'retile' } }\n"),
    ):
        config_path.write_text(source)
        parity(label, ["config", "check"])
        if config_path.read_text() != source:
            raise AssertionError(f"config check rewrote an invalid file during {label}")

    original = "gap = 99\n"
    config_path.write_text(original)
    swift_reset = capture([str(swift_binary), "config", "reset"], env)
    swift_backup = Path(str(config_path) + ".bak").read_bytes()
    swift_written = config_path.read_bytes()

    config_path.write_text(original)
    rust_reset = capture([str(rust_binary), "config", "reset"], env)
    rust_backup = Path(str(config_path) + ".bak").read_bytes()
    rust_written = config_path.read_bytes()
    if rust_reset != swift_reset:
        raise AssertionError(
            f"config reset parity mismatch:\nSwift={swift_reset!r}\nRust={rust_reset!r}"
        )
    if rust_backup != swift_backup or rust_backup.decode() != original:
        raise AssertionError("config reset did not back up the original bytes identically")
    if rust_written != swift_written or rust_written != default_path.read_bytes():
        raise AssertionError("config reset did not write the bundled default byte-for-byte")
    parity("check after reset", ["config", "check"])


def deterministic_standin_slices() -> None:
    """Exercise the four-state, stand-in port and worker slices without Apple APIs.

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
    """Exercise Lua configuration, exact action routing, and tap fallback wiring.

    Real CGEventTap creation, event consumption, re-enable, and daemon-only
    operation belong to `./scripts/test-system`.
    """
    run(["cargo", "test", "-p", "spool-daemon", "hotkey_router::tests"])
    run(["cargo", "test", "-p", "spool-platform", "hotkeys::tests"])


def main() -> int:
    print("Building Swift and Rust migration variants...")
    run(["./scripts/build", "--daemon", "swift"])
    swift_binary = SWIFT_STAGE / "spool"
    swift_stage_before_rust = sha256(swift_binary)
    run(["./scripts/build", "--daemon", "rust"])
    rust_binary = RUST_STAGE / "spool"
    if sha256(swift_binary) != swift_stage_before_rust:
        raise AssertionError("building the Rust variant modified the staged Swift variant")
    if sha256(rust_binary) == swift_stage_before_rust:
        raise AssertionError("Swift and Rust variants unexpectedly staged the same executable")

    with tempfile.TemporaryDirectory(prefix="spool-e2e-", dir="/tmp") as temp:
        root = Path(temp)
        lifecycle_dir = root / "lifecycle"
        sigkill_dir = root / "sigkill"
        signal_dir = root / "signal"
        lock_dir = root / "lock"
        app_dir = root / "app"
        config_dir = root / "config"
        command_dir = root / "commands"
        engine_dir = root / "engine"
        queued_dir = root / "queued"
        focus_dir = root / "focus"
        floating_dir = root / "floating"
        rpc_matrix_dir = root / "rpc-matrix"
        for directory in (
            lifecycle_dir,
            sigkill_dir,
            signal_dir,
            lock_dir,
            app_dir,
            config_dir,
            command_dir,
            engine_dir,
            queued_dir,
            focus_dir,
            floating_dir,
            rpc_matrix_dir,
        ):
            directory.mkdir()

        print("Rust lifecycle status/quit/second-instance: ok")
        lifecycle_round_trip(rust_binary, lifecycle_dir)
        print("SIGKILL stale-socket recovery: ok")
        sigkill_recovery(rust_binary, sigkill_dir)
        print("SIGTERM graceful restore and exactly-once shutdown: ok")
        signal_shutdown(rust_binary, signal_dir)
        print("Shared Swift/Rust instance lock: ok")
        shared_instance_lock(rust_binary, swift_binary, lock_dir)
        print("Real SpoolApp auto-launch/status/quit: ok")
        real_app_autolaunch(app_dir)
        print("Real SpoolApp menu actions and all 11 RPC methods: ok")
        menu_dir = root / "app-menu"
        menu_dir.mkdir()
        real_app_menu_all_actions(menu_dir)
        print("Real SpoolApp three-second status timeout: ok")
        timeout_dir = root / "app-timeout"
        timeout_dir.mkdir()
        real_app_status_timeout(timeout_dir)
        print("Rust/Swift reconcile/toggle/layout/swap CLI and UDS request parity: ok")
        command_parity(rust_binary, swift_binary, command_dir)
        print("CLI help/version/unknown/rpc/config surfaces: ok")
        cli_surface_parity(rust_binary, swift_binary, command_dir)
        print("All 11 RPC methods plus unknown method over sequential real UDS daemons: ok")
        rpc_matrix_parity(rust_binary, swift_binary, root / "rpc-matrix")
        print("Rust daemon reconcile/toggle/layout engine RPC over UDS: ok")
        rust_engine_uds_round_trip(rust_binary, engine_dir)
        print("Rust focus CLI/RPC text, direction graph, and focus state: ok")
        rust_focus_uds_round_trip(rust_binary, focus_dir)
        print("Rust floating RPC/CLI stack, transfer, and accepted outcomes: ok")
        rust_floating_uds_round_trip(rust_binary, floating_dir)
        print("Rust daemon reconcile queued behind closed gate: ok")
        rust_queued_reconcile(rust_binary, queued_dir)
        print("Rust/Swift config order and daemon-independent parity: ok")
        config_command_parity(rust_binary, swift_binary, config_dir)
        print("Deterministic drag/swap/split-handle/four-state slices: ok")
        deterministic_standin_slices()
        print("Deterministic Lua-to-hotkey command and tap fallback slices: ok")
        deterministic_hotkey_slices()

    print("Lifecycle E2E checks passed.")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"E2E failed: {error}", file=sys.stderr)
        raise
