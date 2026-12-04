#!/usr/bin/env python3
"""Alfe closed-beta gateway. Python 3.12+, standard library only.

Run behind a TLS reverse proxy: python3 gateway.py serve.
Admin commands use the same ALFE_DEVICE_DB: pending, approve CODE, revoke CODE.
Only SHA-256 token digests and approval codes are stored. No request logging.
"""
import argparse
from contextlib import closing
from dataclasses import dataclass, field
from email.utils import parsedate_to_datetime
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import socket
import sqlite3
import sys
import time
from urllib.parse import urlsplit

MAX_BODY = 2 * 1024 * 1024
DEFAULT_DB = "/var/lib/alfeai/devices.sqlite3"
TOKEN_PATTERN = re.compile(r"[0-9a-f]{64}", re.ASCII)
CODE_PATTERN = re.compile(r"[0-9a-f]{24}", re.ASCII)


def encode(value):
    return json.dumps(value, ensure_ascii=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def decode(value):
    def reject_constant(_):
        raise ValueError("Invalid JSON")
    return json.loads(value, parse_constant=reject_constant)


class DeviceStore:
    """Independent connections and serialized writes also support the admin CLI."""

    def __init__(self, path, max_pending=10000):
        self.path = str(path)
        self.max_pending = max_pending
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        with closing(self.connect()) as db, db:
            db.execute("PRAGMA journal_mode=WAL")
            db.execute("""CREATE TABLE IF NOT EXISTS devices (
                digest TEXT PRIMARY KEY, code TEXT UNIQUE NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('pending','approved','revoked')),
                created INTEGER NOT NULL, updated INTEGER NOT NULL
            )""")
            db.execute("CREATE INDEX IF NOT EXISTS devices_status ON devices(status, created)")

    def connect(self):
        db = sqlite3.connect(self.path, timeout=5)
        db.execute("PRAGMA busy_timeout=5000")
        return db

    def authorize(self, token):
        if not isinstance(token, str) or not TOKEN_PATTERN.fullmatch(token):
            raise ValueError("Invalid device token")
        digest = hashlib.sha256(token.encode("ascii")).hexdigest()
        code = digest[:24]
        with closing(self.connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            row = db.execute("SELECT status FROM devices WHERE digest=?", (digest,)).fetchone()
            if row:
                return row[0], code
            now = int(time.time())
            db.execute("DELETE FROM devices WHERE status='pending' AND created < ?", (now - 30 * 86400,))
            # Only advertise approval codes actually registered in this database.
            # At capacity ask the client to retry. Never evict approvals.
            count = db.execute("SELECT COUNT(*) FROM devices WHERE status='pending'").fetchone()[0]
            if count >= self.max_pending:
                return "capacity", None
            cursor = db.execute("INSERT OR IGNORE INTO devices VALUES (?, ?, 'pending', ?, ?)",
                                (digest, code, now, now))
            if cursor.rowcount != 1:
                return "capacity", None
            return "pending", code

    def pending(self):
        with closing(self.connect()) as db:
            return [row[0] for row in db.execute("SELECT code FROM devices WHERE status='pending' ORDER BY created, code")]

    def set_status(self, code, status):
        if not isinstance(code, str) or not CODE_PATTERN.fullmatch(code):
            raise ValueError("Expected a 24-character lowercase hexadecimal approval code")
        with closing(self.connect()) as db, db:
            cursor = db.execute("UPDATE devices SET status=?, updated=? WHERE code=?", (status, int(time.time()), code))
            if cursor.rowcount != 1:
                raise ValueError("Unknown approval code; ask the device to connect first")

    def approve(self, code):
        self.set_status(code, "approved")

    def revoke(self, code):
        self.set_status(code, "revoked")


@dataclass(frozen=True)
class Settings:
    base_url: str
    model: str
    api_key: str = field(repr=False)
    timeout: float = 90
    extra_body: dict = field(default_factory=dict, repr=False)

    @classmethod
    def from_env(cls, env=None):
        env = os.environ if env is None else env
        base = env.get("AI_BASE_URL", "").strip().rstrip("/")
        model = env.get("AI_MODEL", "").strip()
        key = env.get("AI_API_KEY", "").strip()
        url = urlsplit(base)
        if (url.scheme != "https" or not url.hostname or url.username is not None or url.password is not None
                or url.query or url.fragment or "?" in base or "#" in base or "\\" in base
                or any(ord(c) < 33 or ord(c) > 126 for c in base)):
            raise ValueError("Invalid AI_BASE_URL; use an HTTPS base without credentials, query, or fragment")
        try:
            port = url.port
        except ValueError:
            raise ValueError("Invalid AI_BASE_URL port") from None
        if port is not None and not 1 <= port <= 65535:
            raise ValueError("Invalid AI_BASE_URL port")
        if not model or len(model) > 256 or any(ord(c) < 32 for c in model):
            raise ValueError("Invalid AI_MODEL")
        if not key or any(ord(c) < 33 or ord(c) > 126 for c in key):
            raise ValueError("Invalid AI_API_KEY")
        try:
            timeout = float(env.get("AI_TIMEOUT_MS", "90000")) / 1000
            extra = decode(env.get("AI_EXTRA_BODY", "{}"))
        except (ValueError, TypeError):
            raise ValueError("Invalid AI_TIMEOUT_MS or AI_EXTRA_BODY") from None
        if not 1 <= timeout <= 300:
            raise ValueError("AI_TIMEOUT_MS must be between 1000 and 300000")
        reserved = {"model", "messages", "tools", "tool_choice", "stream", "functions", "function_call",
                    "api_key", "base_url", "endpoint", "authorization", "provider"}
        if not isinstance(extra, dict) or reserved.intersection(extra) or len(encode(extra)) > 65536:
            raise ValueError("Invalid AI_EXTRA_BODY")
        return cls(base, model, key, timeout, extra)


def tool_calls(value, allow_missing_ids=False):
    if not isinstance(value, list) or len(value) > 128:
        raise ValueError("Invalid tool calls")
    result = []
    for call in value:
        if not isinstance(call, dict) or call.get("type") != "function":
            raise ValueError("Invalid tool call")
        function = call.get("function")
        if (not isinstance(function, dict) or not isinstance(function.get("name"), str)
                or not isinstance(function.get("arguments"), (str, dict))):
            raise ValueError("Invalid tool call")
        arguments = function["arguments"]
        if isinstance(arguments, dict):
            arguments = encode(arguments).decode("ascii")
        safe = {"type": "function", "function": {"name": function["name"], "arguments": arguments}}
        call_id = call.get("id")
        if isinstance(call_id, str) and call_id:
            safe["id"] = call_id
        elif not allow_missing_ids or (call_id is not None and call_id != ""):
            raise ValueError("Invalid tool call ID")
        # For upstream omissions the desktop supplies stable turn-local IDs.
        result.append(safe)
    return result


def message(value, assistant_only=False):
    if not isinstance(value, dict):
        raise ValueError("Invalid message")
    role = value.get("role")
    if role not in ({"assistant"} if assistant_only else {"system", "developer", "user", "assistant", "tool"}):
        raise ValueError("Invalid message role")
    content = value.get("content")
    if not isinstance(content, str) and not (role == "assistant" and content is None):
        raise ValueError("Only text messages are supported")
    result = {"role": role, "content": content}
    if role == "tool":
        if not isinstance(value.get("tool_call_id"), str) or not value["tool_call_id"]:
            raise ValueError("Invalid tool result")
        result["tool_call_id"] = value["tool_call_id"]
    if role == "assistant":
        if "tool_calls" in value and value["tool_calls"] is not None:
            result["tool_calls"] = tool_calls(value["tool_calls"], allow_missing_ids=assistant_only)
        if not content and not result.get("tool_calls"):
            raise ValueError("Assistant message requires text or a tool call")
        # DeepSeek-compatible providers require these fields on tool followups.
        for name in ("reasoning_content", "reasoning"):
            if name in value and (value[name] is None or isinstance(value[name], str)):
                result[name] = value[name]
    return result


def request_payload(value, settings):
    if not isinstance(value, dict) or not isinstance(value.get("messages"), list) or not value["messages"]:
        raise ValueError("Invalid messages")
    result = {"model": settings.model, "messages": [message(m) for m in value["messages"]],
              "stream": False, "temperature": 0.1, "max_tokens": 4096}
    if "tools" in value:
        if not isinstance(value["tools"], list) or len(value["tools"]) > 128:
            raise ValueError("Invalid tools")
        result["tools"] = []
        for tool in value["tools"]:
            if not isinstance(tool, dict) or tool.get("type") != "function" or not isinstance(tool.get("function"), dict):
                raise ValueError("Invalid tool")
            function = tool["function"]
            if not isinstance(function.get("name"), str) or not isinstance(function.get("parameters"), dict):
                raise ValueError("Invalid function")
            safe = {"name": function["name"], "parameters": function["parameters"]}
            if isinstance(function.get("description"), str):
                safe["description"] = function["description"]
            if isinstance(function.get("strict"), bool):
                safe["strict"] = function["strict"]
            result["tools"].append({"type": "function", "function": safe})
    if "tool_choice" in value:
        choice = value["tool_choice"]
        if isinstance(choice, str) and choice in {"auto", "none", "required"}:
            result["tool_choice"] = choice
        elif (isinstance(choice, dict) and choice.get("type") == "function"
              and isinstance(choice.get("function"), dict) and isinstance(choice["function"].get("name"), str)):
            result["tool_choice"] = {"type": "function", "function": {"name": choice["function"]["name"]}}
        else:
            raise ValueError("Invalid tool choice")
    result.update(settings.extra_body)
    return result


def safe_response(value):
    if not isinstance(value, dict) or not isinstance(value.get("choices"), list) or not value["choices"]:
        raise ValueError("Invalid provider response")
    result = []
    for choice in value["choices"]:
        if not isinstance(choice, dict):
            raise ValueError("Invalid provider choice")
        safe = {"message": message(choice.get("message"), assistant_only=True)}
        if choice.get("finish_reason") == "tool_calls" and not safe["message"].get("tool_calls"):
            raise ValueError("Tool action requires at least one tool call")
        if type(choice.get("index")) is int and choice["index"] >= 0:
            safe["index"] = choice["index"]
        if choice.get("finish_reason") in {"stop", "length", "tool_calls", "content_filter", "function_call", None}:
            safe["finish_reason"] = choice.get("finish_reason")
        result.append(safe)
    return {"choices": result}


def retry_after(value):
    if not isinstance(value, str) or len(value) > 100 or any(ord(c) < 32 or ord(c) > 126 for c in value):
        return None
    if re.fullmatch(r"[0-9]{1,10}", value):
        return value
    try:
        parsedate_to_datetime(value)
        return value
    except (ValueError, TypeError, OverflowError):
        return None


def error(status, code, headers=None):
    return status, headers or {}, {"error": {"code": code}}


def read_provider_body(connection, response, deadline):
    length = response.getheader("Content-Length")
    if length is not None and (not re.fullmatch(r"[0-9]+", length) or int(length) > MAX_BODY):
        raise ValueError("Invalid provider content length")
    body = bytearray()
    while True:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise TimeoutError("Provider deadline elapsed")
        # read1 performs at most one socket read, so slow trickles cannot reset
        # the overall deadline indefinitely. The socket also has an idle timeout.
        if getattr(connection, "sock", None) is not None:
            connection.sock.settimeout(remaining)
        chunk = response.read1(min(65536, MAX_BODY + 1 - len(body)))
        if not chunk:
            return bytes(body)
        body.extend(chunk)
        if len(body) > MAX_BODY:
            raise ValueError("Provider response exceeds limit")


class Application:
    def __init__(self, devices, settings):
        self.devices = devices
        self.settings = settings

    def forward(self, payload):
        settings = self.settings
        body = encode(request_payload(payload, settings))
        if len(body) > MAX_BODY:
            return error(413, "body_too_large")
        url = urlsplit(settings.base_url)
        connection = http.client.HTTPSConnection(url.hostname, url.port, timeout=settings.timeout)
        deadline = time.monotonic() + settings.timeout
        try:
            connection.request("POST", url.path.rstrip("/") + "/chat/completions", body=body,
                               headers={"Authorization": "Bearer " + settings.api_key, "Content-Type": "application/json",
                                        "Accept": "application/json", "Accept-Encoding": "identity"})
            response = connection.getresponse()
            headers = {}
            retry = retry_after(response.getheader("Retry-After"))
            if retry is not None:
                headers["Retry-After"] = retry
            # http.client never follows redirects. Never expose Location or bodies.
            if 300 <= response.status < 400:
                return error(502, "upstream_error")
            raw = read_provider_body(connection, response, deadline)
            if not 200 <= response.status < 300:
                code = "upstream_error"
                try:
                    parsed = decode(raw)
                    candidate = parsed.get("error", {}).get("code")
                    if ((type(candidate) is int and 0 <= candidate <= 2**64 - 1)
                            or (isinstance(candidate, str) and re.fullmatch(r"[0-9]{1,20}", candidate))):
                        code = candidate
                except (ValueError, AttributeError, TypeError, RecursionError):
                    pass
                return error(response.status if 400 <= response.status <= 599 else 502, code, headers)
            return 200, {}, safe_response(decode(raw))
        except (TimeoutError, socket.timeout):
            return error(504, "upstream_timeout")
        except (OSError, http.client.HTTPException, ValueError, TypeError, RecursionError):
            return error(502, "upstream_error")
        finally:
            connection.close()


class Handler(BaseHTTPRequestHandler):
    timeout = 15
    server_version = "Alfe"
    sys_version = ""

    def log_message(self, *_):
        pass  # Tokens, conversations, and provider details never enter access logs.

    def send_error(self, code, message=None, explain=None):
        self.reply(*error(code, "invalid_request"))

    def reply(self, status, headers, payload):
        body = encode(payload)
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Connection", "close")
        for name, value in headers.items():
            self.send_header(name, value)
        self.end_headers()
        self.close_connection = True
        self.wfile.write(body)

    def do_GET(self):
        if self.path == "/health":
            self.reply(200, {}, {"status": "ok"})
        else:
            self.reply(*error(404, "not_found"))

    def do_POST(self):
        try:
            self.handle_turn()
        except (BrokenPipeError, ConnectionResetError):
            pass
        except (TimeoutError, socket.timeout):
            self.reply(*error(408, "request_timeout"))
        except (ValueError, TypeError, RecursionError):
            self.reply(*error(400, "invalid_request"))
        except (sqlite3.Error, OSError):
            self.reply(*error(503, "service_unavailable"))

    def handle_turn(self):
        if self.path != "/v1/turn":
            self.reply(*error(404, "not_found"))
            return
        tokens = self.headers.get_all("X-Alfe-Device", [])
        if len(tokens) != 1 or not TOKEN_PATTERN.fullmatch(tokens[0]):
            self.reply(*error(400, "invalid_device"))
            return
        app = self.server.app
        status, code = app.devices.authorize(tokens[0])
        if status == "capacity":
            self.reply(*error(503, "device_capacity", {"Retry-After": "60"}))
            return
        if status != "approved":
            self.reply(403, {}, {"error": {"code": "device_revoked" if status == "revoked" else "device_pending", "device_code": code}})
            return
        lengths = self.headers.get_all("Content-Length", [])
        if self.headers.get("Transfer-Encoding") is not None or len(lengths) != 1 or not re.fullmatch(r"[0-9]{1,10}", lengths[0]):
            self.reply(*error(400, "invalid_request"))
            return
        length = int(lengths[0])
        if length > MAX_BODY:
            self.reply(*error(413, "body_too_large"))
            return
        if self.headers.get_content_type() != "application/json":
            self.reply(*error(415, "invalid_content_type"))
            return
        body = self.rfile.read(length)
        if len(body) != length:
            raise ValueError("Truncated body")
        # An operator may revoke a device while a slow client sends its body.
        status, code = app.devices.authorize(tokens[0])
        if status == "capacity":
            self.reply(*error(503, "device_capacity", {"Retry-After": "60"}))
            return
        if status != "approved":
            self.reply(403, {}, {"error": {"code": "device_revoked" if status == "revoked" else "device_pending", "device_code": code}})
            return
        self.reply(*app.forward(decode(body)))


def main(argv=None):
    parser = argparse.ArgumentParser(description="Alfe closed-beta gateway and device approval")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("serve")
    commands.add_parser("pending")
    for name in ("approve", "revoke"):
        commands.add_parser(name).add_argument("code")
    args = parser.parse_args(argv)
    try:
        os.umask(0o077)
        devices = DeviceStore(os.environ.get("ALFE_DEVICE_DB", DEFAULT_DB))
        if args.command == "pending":
            for code in devices.pending():
                print(code)
        elif args.command in {"approve", "revoke"}:
            getattr(devices, args.command)(args.code)
            print(args.command + "d " + args.code)
        else:
            settings = Settings.from_env()
            with ThreadingHTTPServer(("127.0.0.1", 19327), Handler) as server:
                server.app = Application(devices, settings)
                server.serve_forever()
    except ValueError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    except (sqlite3.Error, OSError):
        print("Gateway unavailable; check service configuration and database permissions", file=sys.stderr)
        return 1
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
