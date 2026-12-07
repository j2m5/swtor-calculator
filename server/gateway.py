#!/usr/bin/env python3
"""Alfe closed-beta gateway. Python 3.12+, standard library only.

Run behind a TLS reverse proxy: python3 gateway.py serve.
Admin commands use ALFE_DEVICE_DB. Usage measurements never store chat content.
"""
import argparse
from contextlib import closing
from dataclasses import dataclass, field
from datetime import datetime
from email.utils import parsedate_to_datetime
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import re
import socket
import sqlite3
from statistics import median
import sys
import time
from urllib.parse import urlsplit

# systemd runs this script with -I. Load the adapter from the installed,
# root-owned script directory even under Python's isolated mode.
if sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))
if __package__:
    from . import responses_api
else:
    import responses_api

MAX_BODY = 2 * 1024 * 1024
WINDOW_SECONDS = 3 * 3600
DEFAULT_QUOTA = 200_000
USAGE_HISTORY = 30 * 86400
SAMPLE_SECONDS = {"normal": 30 * 60, "refit": 20 * 60}
ACTIVITY_BLOCK = 5 * 60
BUILD_TOOLS = {"prepare_requested_build", "simulate_requested_build", "preview_current_refit", "apply_current_refit"}
DEFAULT_DB = "/var/lib/alfeai/devices.sqlite3"
TOKEN_PATTERN = re.compile(r"[0-9a-f]{64}", re.ASCII)
CODE_PATTERN = re.compile(r"[0-9a-f]{24}", re.ASCII)


def encode(value):
    return json.dumps(value, ensure_ascii=True, separators=(",", ":"), allow_nan=False).encode("ascii")


def decode(value):
    def reject_constant(_):
        raise ValueError("Invalid JSON")
    return json.loads(value, parse_constant=reject_constant)


@dataclass(frozen=True)
class Reservation:
    id: int
    started_at: int
    window_start: int
    output_cap: int


class QuotaDenied(Exception):
    def __init__(self, code, retry_in):
        self.code = code
        self.retry_in = retry_in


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
            db.executescript("""
                CREATE TABLE IF NOT EXISTS usage_windows (
                    device TEXT PRIMARY KEY, starts_at INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS quota_windows (
                    device TEXT PRIMARY KEY, starts_at INTEGER NOT NULL, spent INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS quota_holds (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, device TEXT NOT NULL, window_start INTEGER NOT NULL,
                    units INTEGER NOT NULL, expires_at INTEGER NOT NULL);
                CREATE INDEX IF NOT EXISTS holds_by_window ON quota_holds(device, window_start);
                CREATE TABLE IF NOT EXISTS quota_resets (
                    device TEXT PRIMARY KEY, hold_id INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS usage_calls (
                    device TEXT NOT NULL, window_start INTEGER NOT NULL, started_at INTEGER NOT NULL,
                    model TEXT NOT NULL, input INTEGER NOT NULL, output INTEGER NOT NULL, estimated INTEGER NOT NULL,
                    build_call INTEGER NOT NULL);
                CREATE INDEX IF NOT EXISTS usage_device_time ON usage_calls(device, started_at);
                CREATE INDEX IF NOT EXISTS usage_time ON usage_calls(started_at);
                CREATE TABLE IF NOT EXISTS usage_tracking (
                    id INTEGER PRIMARY KEY CHECK(id=1), since INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS usage_samples (
                    device TEXT NOT NULL, kind TEXT NOT NULL, starts_at INTEGER NOT NULL, ends_at INTEGER NOT NULL,
                    PRIMARY KEY (device, starts_at));
            """)
            db.execute("INSERT OR IGNORE INTO usage_tracking VALUES (1, ?)", (int(time.time()),))

    def connect(self):
        db = sqlite3.connect(self.path, timeout=5)
        db.execute("PRAGMA busy_timeout=5000")
        return db

    def authorize(self, token, *, register=True, automatic=False):
        if not isinstance(token, str) or not TOKEN_PATTERN.fullmatch(token):
            raise ValueError("Invalid device token")
        digest = hashlib.sha256(token.encode("ascii")).hexdigest()
        code = digest[:24]
        with closing(self.connect()) as db, db:
            if register:
                db.execute("BEGIN IMMEDIATE")
            row = db.execute("SELECT digest, status FROM devices WHERE code=?", (code,)).fetchone()
            if row:
                if row[0] != digest:
                    return "capacity", None
                if automatic and row[1] == "pending":
                    if register:
                        db.execute("UPDATE devices SET status='approved', updated=? WHERE digest=?",
                                   (int(time.time()), digest))
                    return "approved", code
                return row[1], code
            if not register:
                # Automatic access starts immediately. A quota read never creates a record or a window.
                return ("approved", code) if automatic else ("unregistered", None)
            now = int(time.time())
            if not automatic:
                db.execute("DELETE FROM devices WHERE status='pending' AND created < ?", (now - 30 * 86400,))
                count = db.execute("SELECT COUNT(*) FROM devices WHERE status='pending'").fetchone()[0]
                if count >= self.max_pending:
                    return "capacity", None
            status = "approved" if automatic else "pending"
            cursor = db.execute("INSERT OR IGNORE INTO devices VALUES (?, ?, ?, ?, ?)",
                                (digest, code, status, now, now))
            if cursor.rowcount != 1:
                return "capacity", None
            return status, code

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

    def reset_quota(self, *, device=None, all_devices=False):
        if (device is not None) == bool(all_devices):
            raise ValueError("Specify exactly one device or all devices")
        if device is not None and (not isinstance(device, str) or not CODE_PATTERN.fullmatch(device)):
            raise ValueError("Expected a 24-character lowercase hexadecimal approval code")
        with closing(self.connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            if device is not None and not db.execute("SELECT 1 FROM devices WHERE code=?", (device,)).fetchone():
                raise ValueError("Unknown approval code; ask the device to connect first")
            # AUTOINCREMENT is never reused. Keep receipts so late successes still
            # enter measurements once, but never charge a restored budget, even
            # when the next window starts in the same second as the old one.
            cutoff, = db.execute("SELECT COALESCE((SELECT seq FROM sqlite_sequence WHERE name='quota_holds'), 0)").fetchone()
            target = " WHERE code=?" if device is not None else ""
            params = (device,) if device is not None else ()
            changed = db.execute("INSERT OR REPLACE INTO quota_resets SELECT code, ? FROM devices" + target,
                                 (cutoff, *params)).rowcount
            if device is None:
                db.execute("DELETE FROM quota_windows")
            else:
                db.execute("DELETE FROM quota_windows WHERE device=?", (device,))
            return changed

    @staticmethod
    def window_balance(db, device, now):
        # If a receipt is lost in a process/storage failure, keep its reservation as an estimate
        # until the window resets. A late receipt atomically replaces it with the actual usage.
        return db.execute("""
            SELECT w.starts_at,
                   w.spent + COALESCE(SUM(CASE WHEN h.expires_at <= ? THEN h.units END), 0),
                   COALESCE(SUM(CASE WHEN h.expires_at > ? THEN h.units END), 0)
              FROM quota_windows w LEFT JOIN quota_holds h ON h.device=w.device AND h.window_start=w.starts_at
                   AND h.id > COALESCE((SELECT hold_id FROM quota_resets WHERE device=w.device), 0)
             WHERE w.device=? AND w.starts_at > ? GROUP BY w.device
            """, (now, now, device, now - WINDOW_SECONDS)).fetchone()

    def quota(self, device, limit, now):
        with closing(self.connect()) as db:
            row = self.window_balance(db, device, now)
        if not row:
            return {"limit": limit, "remaining": limit, "resets_in": 0}
        start, spent, _held = row
        return {"limit": limit, "remaining": max(0, limit - spent), "resets_in": min(WINDOW_SECONDS, start + WINDOW_SECONDS - now)}

    def reserve(self, device, limit, input_estimate, max_output, timeout):
        # Admission and the hold are one transaction, even for simultaneous chats on different connections.
        with closing(self.connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            now = int(time.time())
            row = self.window_balance(db, device, now)
            if row:
                start, spent, held = row
            else:
                start, spent, held = now, 0, 0
                db.execute("INSERT OR REPLACE INTO quota_windows VALUES (?, ?, 0)", (device, start))
                db.execute("DELETE FROM quota_holds WHERE expires_at < ?", (now - USAGE_HISTORY,))
                db.execute("DELETE FROM usage_calls WHERE started_at < ?", (now - USAGE_HISTORY,))
                db.execute("DELETE FROM usage_samples WHERE starts_at < ?", (now - USAGE_HISTORY,))
            remaining = max(0, limit - spent)
            if remaining == 0:
                raise QuotaDenied(42901, start + WINDOW_SECONDS - now)
            if input_estimate >= remaining:
                raise QuotaDenied(42902, start + WINDOW_SECONDS - now if spent else None)
            output_cap = min(max_output, remaining - held - input_estimate)
            if output_cap <= 0:
                raise QuotaDenied(42903, None)
            # Operator measurements keep their own fixed interval across
            # administrative budget resets and the next admitted request.
            db.execute("""INSERT INTO usage_windows VALUES (?, ?)
                          ON CONFLICT(device) DO UPDATE SET starts_at=excluded.starts_at
                          WHERE usage_windows.starts_at <= ?""", (device, now, now - WINDOW_SECONDS))
            hold = db.execute("INSERT INTO quota_holds(device,window_start,units,expires_at) VALUES (?,?,?,?)",
                              (device, start, input_estimate + output_cap, now + math.ceil(timeout) + 60))
            return Reservation(hold.lastrowid, now, start, output_cap)

    def release(self, hold_id):
        with closing(self.connect()) as db, db:
            db.execute("DELETE FROM quota_holds WHERE id=?", (hold_id,))

    def record_usage(self, device, window_start, started_at, model, usage, *, build_call=False, hold_id=None):
        with closing(self.connect()) as db, db:
            if hold_id is not None:
                deleted = db.execute("DELETE FROM quota_holds WHERE id=? AND device=? AND window_start=?",
                                     (hold_id, device, window_start))
                if not deleted.rowcount:
                    return
                db.execute("""UPDATE quota_windows SET spent=spent+? WHERE device=? AND starts_at=?
                              AND ? > COALESCE((SELECT hold_id FROM quota_resets WHERE device=?), 0)""",
                           (usage[0] + usage[1], device, window_start, hold_id, device))
            db.execute("""INSERT INTO usage_calls (device, window_start, started_at, model, input, output, estimated, build_call)
                          VALUES (?, ?, ?, ?, ?, ?, ?, ?)""", (device, window_start, started_at, model, *usage, build_call))

    def usage_report(self, now):
        with closing(self.connect()) as db:
            db.row_factory = sqlite3.Row
            rows = db.execute("""
                SELECT w.device, w.starts_at, w.starts_at + ? AS resets_at, COUNT(c.device) AS calls,
                       COALESCE(SUM(c.input), 0) AS input, COALESCE(SUM(c.output), 0) AS output,
                       COALESCE(SUM(c.input + c.output), 0) AS units, COALESCE(SUM(c.estimated), 0) AS estimated_calls
                FROM usage_windows w LEFT JOIN usage_calls c ON c.device=w.device
                    AND c.started_at >= w.starts_at AND c.started_at < w.starts_at + ?
                WHERE w.starts_at > ? AND w.starts_at <= ? GROUP BY w.device ORDER BY w.device
                """, (WINDOW_SECONDS, WINDOW_SECONDS, now - WINDOW_SECONDS, now))
            return [dict(row) for row in rows]

    def add_sample(self, device, kind, start):
        end = start + SAMPLE_SECONDS[kind]
        with closing(self.connect()) as db, db:
            db.execute("BEGIN IMMEDIATE")
            if not db.execute("SELECT 1 FROM devices WHERE code=? AND status != 'pending'", (device,)).fetchone():
                raise ValueError("Unknown participating device")
            since, = db.execute("SELECT since FROM usage_tracking WHERE id=1").fetchone()
            if start < max(since, int(time.time()) - USAGE_HISTORY):
                raise ValueError("Sample starts outside the recorded history")
            overlap = db.execute("""SELECT kind, starts_at FROM usage_samples
                                    WHERE device=? AND starts_at < ? AND ends_at > ?""", (device, end, start)).fetchone()
            if overlap is None:
                db.execute("INSERT INTO usage_samples VALUES (?, ?, ?, ?)", (device, kind, start, end))
            elif overlap != (kind, start):
                raise ValueError("Calibration samples on one device cannot overlap")
        return {"device": device, "kind": kind, "starts_at": start, "ends_at": end}

    def calibration(self, now):
        with closing(self.connect()) as db:
            db.row_factory = sqlite3.Row
            db.execute("BEGIN")  # Marked and automatic samples must see the same calls and annotations.
            samples = [dict(row) for row in db.execute("""
                SELECT s.*, 'marked' AS source, COUNT(c.model) AS calls, COUNT(DISTINCT c.model) AS model_count, MIN(c.model) AS model,
                       COALESCE(SUM(c.input), 0) AS input, COALESCE(SUM(c.output), 0) AS output,
                       COALESCE(SUM(c.estimated), 0) AS estimated_calls
                FROM usage_samples s LEFT JOIN usage_calls c ON c.device=s.device
                    AND c.started_at >= s.starts_at AND c.started_at < s.ends_at AND c.started_at <= ?
                WHERE s.starts_at >= ? GROUP BY s.device, s.starts_at ORDER BY s.starts_at, s.device
                """, (now, now - USAGE_HISTORY))]
            samples.extend(automatic_samples(db, now))
        samples.sort(key=lambda s: (s["starts_at"], s["device"]))
        by_model = {}
        for sample in samples:
            models = sample.pop("model_count")
            sample["units"] = sample["input"] + sample["output"]
            if models != 1:
                sample["model"] = None
            if now < sample["starts_at"]:
                sample["status"] = "scheduled"
            elif now < sample["ends_at"]:
                sample["status"] = "active"
            elif models == 0:
                sample["status"] = "empty"
            elif models > 1:
                sample["status"] = "mixed_models"
            else:
                sample["status"] = "complete"
                values = by_model.setdefault(sample["model"], {"normal": [], "refit": []})
                values[sample["kind"]].append(sample["units"])
        recommendations = {}
        for model, values in by_model.items():
            medians = {kind: median(units) if units else None for kind, units in values.items()}
            counts = {kind: len(units) for kind, units in values.items()}
            recommendations[model] = {"samples": counts, "median_units": medians,
                                      "budget": math.ceil(max(medians.values())) if min(counts.values()) >= 2 else None}
        return {"samples": samples, "models": recommendations}


def automatic_samples(db, now):
    # Only use complete active blocks. Explicitly marked sessions take precedence.
    since, = db.execute("SELECT since FROM usage_tracking WHERE id=1").fetchone()
    blocks = db.execute("""
        WITH blocks AS (
            SELECT device, (started_at / :size) * :size AS start, MIN(model) AS model,
                   COUNT(*) AS calls, SUM(build_call) AS builds, SUM(input) AS input, SUM(output) AS output,
                   SUM(estimated) AS estimated_calls
            FROM usage_calls WHERE started_at >= :earliest AND started_at < :latest
            GROUP BY device, start HAVING COUNT(DISTINCT model) = 1)
        SELECT * FROM blocks b WHERE b.start >= :earliest AND NOT EXISTS (
            SELECT 1 FROM usage_samples s WHERE s.device=b.device AND s.starts_at < b.start + :size AND s.ends_at > b.start)
        ORDER BY b.device, b.start
        """, {"size": ACTIVITY_BLOCK, "earliest": max(since, now - USAGE_HISTORY),
              "latest": now - now % ACTIVITY_BLOCK}).fetchall()
    i = 0
    while i < len(blocks):
        first = blocks[i]
        for kind in ("refit", "normal"):
            count = SAMPLE_SECONDS[kind] // ACTIVITY_BLOCK
            span = blocks[i:i + count]
            if len(span) < count or any(
                b["device"] != first["device"] or b["model"] != first["model"]
                or b["start"] != first["start"] + j * ACTIVITY_BLOCK for j, b in enumerate(span)
            ):
                continue
            totals = {key: sum(b[key] for b in span) for key in ("calls", "builds", "input", "output", "estimated_calls")}
            builds = totals.pop("builds")
            if kind == "refit" and builds != totals["calls"]:
                continue
            if kind == "normal" and builds * 2 > totals["calls"]:
                continue
            yield {"device": first["device"], "kind": kind, "source": "auto", "model": first["model"],
                   "model_count": 1, "starts_at": first["start"], "ends_at": first["start"] + SAMPLE_SECONDS[kind], **totals}
            i += count
            break
        else:
            i += 1


@dataclass(frozen=True)
class Provider:
    base_url: str
    model: str
    api_key: str = field(repr=False)
    api_format: str = "chat_completions"
    extra_body: dict = field(default_factory=dict, repr=False)

    @classmethod
    def from_env(cls, env, prefix):
        base = env.get(prefix + "BASE_URL", "").strip().rstrip("/")
        model = env.get(prefix + "MODEL", "").strip()
        key = env.get(prefix + "API_KEY", "").strip()
        api_format = env.get(prefix + "API_FORMAT", "chat_completions").strip()
        url = urlsplit(base)
        if (url.scheme != "https" or not url.hostname or url.username is not None or url.password is not None
                or url.query or url.fragment or "?" in base or "#" in base or "\\" in base
                or any(ord(c) < 33 or ord(c) > 126 for c in base)):
            raise ValueError(f"Invalid {prefix}BASE_URL")
        try:
            port = url.port
        except ValueError:
            raise ValueError(f"Invalid {prefix}BASE_URL port") from None
        if port is not None and not 1 <= port <= 65535:
            raise ValueError(f"Invalid {prefix}BASE_URL port")
        if not model or len(model) > 256 or any(ord(c) < 32 for c in model):
            raise ValueError(f"Invalid {prefix}MODEL")
        if not key or any(ord(c) < 33 or ord(c) > 126 for c in key):
            raise ValueError(f"Invalid {prefix}API_KEY")
        if api_format not in {"responses", "chat_completions"}:
            raise ValueError(f"Invalid {prefix}API_FORMAT")
        try:
            extra = decode(env.get(prefix + "EXTRA_BODY", "{}"))
        except (ValueError, TypeError):
            raise ValueError(f"Invalid {prefix}EXTRA_BODY") from None
        reserved = {"model", "messages", "tools", "tool_choice", "stream", "functions", "function_call",
                    "api_key", "base_url", "endpoint", "authorization", "provider", "input", "instructions",
                    "store", "previous_response_id", "conversation", "background", "include",
                    "max_output_tokens", "max_completion_tokens"}
        if not isinstance(extra, dict) or reserved.intersection(extra) or len(encode(extra)) > 65536:
            raise ValueError(f"Invalid {prefix}EXTRA_BODY")
        if "max_tokens" in extra and (type(extra["max_tokens"]) is not int or extra["max_tokens"] < 1):
            raise ValueError(f"Invalid {prefix}EXTRA_BODY max_tokens")
        return cls(base, model, key, api_format, extra)


@dataclass(frozen=True)
class Settings:
    primary: Provider
    fallback: Provider | None
    timeout: float
    primary_timeout: float
    quota_units: int
    automatic_access: bool

    @classmethod
    def from_env(cls, env=None):
        env = os.environ if env is None else env
        primary = Provider.from_env(env, "AI_")
        fallback = None
        if any(name.startswith("AI_FALLBACK_") and value.strip() for name, value in env.items()):
            fallback = Provider.from_env(env, "AI_FALLBACK_")
        try:
            timeout = float(env.get("AI_TIMEOUT_MS", "90000")) / 1000
            primary_timeout = (float(env["AI_PRIMARY_TIMEOUT_MS"]) / 1000 if "AI_PRIMARY_TIMEOUT_MS" in env
                               else min(20, timeout / 2))
        except (ValueError, TypeError):
            raise ValueError("Invalid provider timeout") from None
        if not 1 <= timeout <= 300:
            raise ValueError("AI_TIMEOUT_MS must be between 1000 and 300000")
        if fallback and not 0 < primary_timeout < timeout:
            raise ValueError("AI_PRIMARY_TIMEOUT_MS must leave time for the fallback")
        quota = env.get("AI_QUOTA_UNITS", str(DEFAULT_QUOTA))
        if not re.fullmatch(r"[1-9][0-9]{0,8}", quota):
            raise ValueError("AI_QUOTA_UNITS must be a positive integer of at most nine digits")
        access = env.get("ALFE_DEVICE_ACCESS", "automatic")
        if access not in {"automatic", "manual"}:
            raise ValueError("ALFE_DEVICE_ACCESS must be automatic or manual")
        return cls(primary, fallback, timeout, primary_timeout if fallback else timeout, int(quota), access == "automatic")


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
        if "alfe_reasoning_items" in value:
            result["alfe_reasoning_items"] = responses_api.reasoning_items(value["alfe_reasoning_items"])
    return result


def request_payload(value, settings):
    if not isinstance(value, dict) or not isinstance(value.get("messages"), list) or not value["messages"]:
        raise ValueError("Invalid messages")
    result = {"messages": [message(m) for m in value["messages"]],
              "max_tokens": settings.primary.extra_body.get("max_tokens", 4096)}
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


def estimate_units(value):
    # Estimate the model-facing text, not the ASCII-escaped HTTP representation of Russian.
    text = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    return (len(text.encode("utf-8", errors="replace")) + 3) // 4


def estimate_input(request):
    return estimate_units({key: request[key] for key in ("messages", "tools", "tool_choice") if key in request})


def completion_usage(upstream, request, reply):
    usage = upstream.get("usage")
    usage = usage if isinstance(usage, dict) else {}

    def counter(*names):
        for name in names:
            value = usage.get(name)
            if type(value) is int and 0 <= value <= 2**31 - 1:
                return value
        return None

    prompt = counter("prompt_tokens", "input_tokens")
    completion = counter("completion_tokens", "output_tokens")
    total = counter("total_tokens")
    if prompt is not None and completion is not None:
        if prompt + completion > 0:
            return prompt, completion, False
        prompt = completion = None  # Some compatible endpoints return an all-zero placeholder.
    if total:
        if prompt is not None and prompt <= total:
            return prompt, total - prompt, False
        if completion is not None and completion <= total:
            return total - completion, completion, False
    estimate_split = prompt is None and completion is None
    if prompt is None:
        prompt = estimate_input(request)
    if completion is None:
        completion = estimate_units([choice["message"] for choice in reply["choices"]])
    if total and estimate_split:
        # A total alone is authoritative for the sum. Only its split is estimated.
        prompt = round(total * prompt / (prompt + completion))
        completion = total - prompt
    return prompt, completion, True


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


class UpstreamFailure(Exception):
    def __init__(self, status, code, *, retryable=False, headers=None):
        self.reply = error(status, code, headers)
        self.retryable = retryable


def provider_failure(status, details, retry=None):
    details = details if isinstance(details, dict) else {}
    labels = {details[k].lower() for k in ("code", "type") if isinstance(details.get(k), str)}
    retryable = status in (408, 429) or 500 <= status < 600
    terminal = {"content_filter", "content_policy_violation", "permission_denied", "insufficient_permissions",
                "access_denied", "invalid_api_key", "unsupported_country_region_territory", "account_deactivated"}
    if retryable and (terminal.intersection(labels) or any(label.startswith("safety_") for label in labels)):
        return UpstreamFailure(403, "upstream_error")
    candidate = details.get("code")
    numeric = ((type(candidate) is int and 0 <= candidate <= 2**64 - 1)
               or (isinstance(candidate, str) and re.fullmatch(r"[0-9]{1,20}", candidate)))
    return UpstreamFailure(status if 400 <= status <= 599 else 502, candidate if numeric else "upstream_error",
                           retryable=retryable, headers={"Retry-After": retry} if retry is not None else {})


def provider_call(provider, request, output_cap, timeout, deadline):
    options = dict(provider.extra_body)
    output_cap = min(output_cap, options.pop("max_tokens", output_cap))
    if provider.api_format == "responses":
        if output_cap < 16:
            raise UpstreamFailure(429, 42902)
        payload = responses_api.request_payload(request, provider.model, options, output_cap)
        endpoint = "/responses"
    else:
        # Encrypted Responses state belongs only to its originating protocol.
        history = [{k: v for k, v in msg.items() if k != "alfe_reasoning_items"} for msg in request["messages"]]
        payload = dict(request, messages=history, model=provider.model, stream=False, temperature=0.1)
        payload.update(options)
        payload["max_tokens"] = output_cap
        endpoint = "/chat/completions"
    body = encode(payload)
    if len(body) > MAX_BODY:
        raise UpstreamFailure(413, "body_too_large")
    url = urlsplit(provider.base_url)
    connection = http.client.HTTPSConnection(url.hostname, url.port, timeout=timeout)
    try:
        connection.request("POST", url.path.rstrip("/") + endpoint, body=body,
                           headers={"Authorization": "Bearer " + provider.api_key, "Content-Type": "application/json",
                                    "Accept": "application/json", "Accept-Encoding": "identity"})
        if getattr(connection, "sock", None) is not None:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("Provider deadline elapsed")
            connection.sock.settimeout(remaining)
        response = connection.getresponse()
        if 300 <= response.status < 400:
            raise UpstreamFailure(502, "upstream_error")
        if not 200 <= response.status < 300:
            try:
                details = decode(read_provider_body(connection, response, deadline)).get("error")
            except (OSError, http.client.HTTPException, ValueError, AttributeError, TypeError, RecursionError):
                details = None
            raise provider_failure(response.status, details, retry_after(response.getheader("Retry-After")))
        upstream = decode(read_provider_body(connection, response, deadline))
        if provider.api_format == "responses":
            if isinstance(upstream, dict) and upstream.get("status") == "failed":
                details = upstream.get("error")
                code = details.get("code") if isinstance(details, dict) else None
                status = {"server_error": 500, "service_unavailable": 503, "rate_limit_exceeded": 429,
                          "insufficient_quota": 429, "credit_balance_exhausted": 429}.get(code, 400) if isinstance(code,str) else 502
                raise provider_failure(status, details)
            upstream = responses_api.completion(upstream)
        reply = safe_response(upstream)
        if provider.api_format == "chat_completions":
            for choice in reply["choices"]:
                choice["message"].pop("alfe_reasoning_items", None)
        return reply, completion_usage(upstream, request, reply)
    finally:
        connection.close()


class Application:
    def __init__(self, devices, settings):
        self.devices = devices
        self.settings = settings

    def forward(self, request, device):
        settings = self.settings
        if len(encode(request)) > MAX_BODY:
            return error(413, "body_too_large")
        try:
            hold = self.devices.reserve(device, settings.quota_units, estimate_input(request),
                                        request["max_tokens"], settings.timeout)
        except QuotaDenied as denied:
            headers = {"Retry-After": str(denied.retry_in)} if denied.retry_in else {}
            return error(429, denied.code, headers)
        started = time.monotonic()
        completed = False
        try:
            provider = settings.primary
            deadline = started + settings.primary_timeout
            try:
                reply, usage = self.call(provider, request, hold.output_cap, settings.primary_timeout, deadline)
            except UpstreamFailure as primary_error:
                if not primary_error.retryable or not settings.fallback:
                    return primary_error.reply
                provider = settings.fallback
                deadline = started + settings.timeout
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    return primary_error.reply
                reply, usage = self.call(provider, request, hold.output_cap, remaining, deadline)
            completed = True
            tools = request.get("tools", [])
            build_call = len(tools) == 1 and tools[0]["function"]["name"] in BUILD_TOOLS
            for attempt in range(2):
                try:
                    self.devices.record_usage(device, hold.window_start, hold.started_at, provider.model,
                                              usage, build_call=build_call, hold_id=hold.id)
                    break
                except sqlite3.Error:
                    if attempt == 1:
                        print("Quota settlement unavailable; reservation retained", file=sys.stderr)
            return 200, {}, reply
        except UpstreamFailure as failure:
            return failure.reply
        finally:
            if not completed:
                try:
                    self.devices.release(hold.id)
                except sqlite3.Error:
                    print("Quota release unavailable; reservation retained", file=sys.stderr)

    @staticmethod
    def call(provider, request, cap, timeout, deadline):
        try:
            return provider_call(provider, request, cap, timeout, deadline)
        except (TimeoutError, socket.timeout):
            raise UpstreamFailure(504, "upstream_timeout", retryable=True) from None
        except (OSError, http.client.HTTPException):
            raise UpstreamFailure(502, "upstream_error", retryable=True) from None
        except (ValueError, TypeError, RecursionError):
            raise UpstreamFailure(502, "upstream_error") from None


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
        elif self.path == "/v1/quota":
            try:
                device = self.approved_device(register=False)
                if device:
                    app = self.server.app
                    self.reply(200, {}, app.devices.quota(device, app.settings.quota_units, int(time.time())))
            except sqlite3.Error:
                self.reply(*error(503, "service_unavailable"))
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

    def approved_device(self, *, register):
        tokens = self.headers.get_all("X-Alfe-Device", [])
        if len(tokens) != 1 or not TOKEN_PATTERN.fullmatch(tokens[0]):
            self.reply(*error(400, "invalid_device"))
            return
        app = self.server.app
        status, code = app.devices.authorize(tokens[0], register=register, automatic=app.settings.automatic_access)
        if status == "capacity":
            self.reply(*error(503, "device_capacity", {"Retry-After": "60"}))
            return
        if status != "approved":
            if status == "unregistered":
                self.reply(*error(403, "device_unregistered"))
            else:
                self.reply(403, {}, {"error": {"code": "device_revoked" if status == "revoked" else "device_pending", "device_code": code}})
            return
        return code

    def handle_turn(self):
        if self.path != "/v1/turn":
            self.reply(*error(404, "not_found"))
            return
        app = self.server.app
        if not self.approved_device(register=not app.settings.automatic_access):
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
        request = request_payload(decode(body), app.settings)
        # Recheck revocation after reading the body. Enroll automatic devices only on a valid turn.
        device = self.approved_device(register=app.settings.automatic_access)
        if device:
            self.reply(*app.forward(request, device))


def main(argv=None):
    parser = argparse.ArgumentParser(description="Alfe closed-beta gateway and device approval")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("serve")
    commands.add_parser("pending")
    commands.add_parser("usage", help="show measured input and output in current three-hour windows")
    reset = commands.add_parser("reset-quota", help="restore device budgets without changing access or usage history")
    targets = reset.add_mutually_exclusive_group(required=True)
    targets.add_argument("--device", metavar="CODE", help="reset one registered device")
    targets.add_argument("--all", action="store_true", help="reset every registered device")
    sample = commands.add_parser("sample", help="mark a timed activity sample for an approved device")
    sample.add_argument("code")
    sample.add_argument("kind", choices=SAMPLE_SECONDS)
    sample.add_argument("--start", help="ISO 8601 timestamp with timezone (default: now)")
    commands.add_parser("calibration", help="compare completed normal and refit samples for each model")
    for name in ("approve", "revoke"):
        commands.add_parser(name).add_argument("code")
    args = parser.parse_args(argv)
    try:
        os.umask(0o077)
        devices = DeviceStore(os.environ.get("ALFE_DEVICE_DB", DEFAULT_DB))
        if args.command == "reset-quota":
            count = devices.reset_quota(device=args.device, all_devices=args.all)
            print(f"Quota reset for {count} device(s)")
        elif args.command == "usage":
            print(json.dumps(devices.usage_report(int(time.time())), indent=2))
        elif args.command == "sample":
            start = int(time.time())
            if args.start is not None:
                date = datetime.fromisoformat(args.start)
                if date.tzinfo is None:
                    raise ValueError("Specify a timezone in the sample start time")
                start = int(date.timestamp())
            print(json.dumps(devices.add_sample(args.code, args.kind, start), indent=2))
        elif args.command == "calibration":
            print(json.dumps(devices.calibration(int(time.time())), indent=2))
        elif args.command == "pending":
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
