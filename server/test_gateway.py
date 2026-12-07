"""Offline gateway contract tests: no sockets or provider credentials required."""
import contextlib
from concurrent.futures import ThreadPoolExecutor
from dataclasses import replace
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

try:
    import gateway
except ImportError:
    gateway = None

TOKEN = "a" * 64
CODE = hashlib.sha256(TOKEN.encode("ascii")).hexdigest()[:24]
PAYLOAD = {"messages": [{"role": "user", "content": "Optimize my gear"}]}


class Socket:
    def __init__(self, data):
        self.input = io.BytesIO(data)
        self.output = bytearray()

    def makefile(self, *args, **kwargs):
        return self.input

    def sendall(self, data):
        self.output.extend(data)

    def settimeout(self, value):
        pass


class ProviderResponse:
    def __init__(self, body, status=200, headers=None):
        self.status = status
        self.headers = headers or {}
        self.body = io.BytesIO(body if isinstance(body, bytes) else json.dumps(body).encode())

    def getheader(self, name, default=None):
        return self.headers.get(name, default)

    def read(self, n=-1):
        return self.body.read(n)

    def read1(self, n=-1):
        return self.body.read(n)


class Connection:
    def __init__(self, response):
        self.response = response
        self.requests = []
        self.closed = False

    def request(self, method, path, body=None, headers=None):
        self.requests.append((method, path, json.loads(body), headers))

    def getresponse(self):
        return self.response

    def close(self):
        self.closed = True


class GatewayTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(gateway, "gateway implementation does not exist yet")
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.path = str(Path(self.temp.name) / "devices.sqlite3")
        self.devices = gateway.DeviceStore(self.path)
        self.settings = gateway.Settings.from_env({
            "AI_BASE_URL": "https://provider.invalid/v1",
            "AI_MODEL": "operator-model",
            "AI_API_KEY": "server-secret",
            "ALFE_DEVICE_ACCESS": "manual",
        })
        self.connection = Connection(ProviderResponse({
            "model": "operator-model", "provider": "private-provider", "id": "private-id",
            "choices": [{"index": 0, "finish_reason": "stop", "message": {
                "role": "assistant", "content": "Done", "provider": "private-provider",
            }}],
        }))
        self.transport = patch("gateway.http.client.HTTPSConnection", return_value=self.connection)
        self.https = self.transport.start()
        self.addCleanup(self.transport.stop)
        self.app = gateway.Application(self.devices, self.settings)

    def request(self, payload=PAYLOAD, token=TOKEN, path="/v1/turn", headers=None, raw=None, method="POST"):
        body = json.dumps(payload).encode() if raw is None else raw
        fields = {"Host": "localhost", "Content-Type": "application/json", "Content-Length": str(len(body))}
        if token is not None:
            fields["X-Alfe-Device"] = token
        fields.update(headers or {})
        wire = f"{method} {path} HTTP/1.1\r\n".encode()
        wire += "".join(f"{key}: {value}\r\n" for key, value in fields.items()).encode() + b"\r\n" + body
        socket = Socket(wire)
        server = type("Server", (), {"app": self.app})()
        with contextlib.redirect_stderr(io.StringIO()) as logs:
            gateway.Handler(socket, ("127.0.0.1", 12345), server)
        self.assertNotIn(TOKEN, logs.getvalue())
        head, body = bytes(socket.output).split(b"\r\n\r\n", 1)
        return int(head.split()[1]), head.decode(), json.loads(body)

    def approve(self):
        self.request()
        self.devices.approve(CODE)

    def quota(self, token=TOKEN):
        return self.request(path="/v1/quota", token=token, method="GET")

    def provider_pair(self, **overrides):
        env = {"AI_BASE_URL": "https://primary.invalid/v1", "AI_MODEL": "primary-model", "AI_API_KEY": "primary-key",
               "AI_API_FORMAT": "responses", "AI_EXTRA_BODY": '{"reasoning":{"effort":"medium"}}',
               "AI_FALLBACK_BASE_URL": "https://reserve.invalid/team/v1", "AI_FALLBACK_MODEL": "reserve-model",
               "AI_FALLBACK_API_KEY": "reserve-key", "AI_FALLBACK_API_FORMAT": "chat_completions",
               "AI_FALLBACK_EXTRA_BODY": '{"chat_template_kwargs":{"enable_thinking":false}}',
               "AI_PRIMARY_TIMEOUT_MS": "15000", "AI_TIMEOUT_MS": "90000"}
        self.app.settings = gateway.Settings.from_env(dict(env, **overrides))

    def test_primary_responses_is_preferred_and_recovery_returns_to_primary(self):
        self.provider_pair()
        primary_reply = {"status": "completed", "output": [{"type": "message", "role": "assistant", "content": [
            {"type": "output_text", "text": "OK"}]}], "usage": {"input_tokens": 18, "output_tokens": 3}}
        primary = Connection(ProviderResponse(primary_reply))
        self.https.side_effect = [Connection(ProviderResponse({"error":{"code":"credit_balance_exhausted"}}, 429)),
                                  self.connection, primary]
        self.completion({"prompt_tokens": 21, "completion_tokens": 5}, content="Backup")
        status, _, first = self.request()
        self.assertEqual(status, 200)
        self.assertEqual(first["choices"][0]["message"]["content"], "Backup")
        status, _, second = self.request()
        self.assertEqual(status, 200)
        self.assertEqual(second["choices"][0]["message"]["content"], "OK")
        self.assertEqual([call.args[0] for call in self.https.call_args_list],
                         ["primary.invalid", "reserve.invalid", "primary.invalid"])
        self.assertLessEqual(self.https.call_args_list[0].kwargs["timeout"], 15)
        self.assertLessEqual(self.https.call_args_list[1].kwargs["timeout"], 90)
        _, path, body, headers = self.connection.requests[0]
        self.assertEqual((path, body["model"], headers["Authorization"]), ("/team/v1/chat/completions", "reserve-model", "Bearer reserve-key"))
        self.assertNotIn("reasoning", body)
        self.assertEqual(body["chat_template_kwargs"], {"enable_thinking": False})
        _, path, body, headers = primary.requests[0]
        self.assertEqual((path, body["model"], headers["Authorization"]), ("/v1/responses", "primary-model", "Bearer primary-key"))
        self.assertEqual(body["reasoning"], {"effort":"medium"})
        self.assertFalse(body["store"])
        self.assertNotIn("chat_template_kwargs", body)
        with contextlib.closing(self.devices.connect()) as db:
            self.assertEqual(db.execute("SELECT model,input,output FROM usage_calls ORDER BY rowid").fetchall(),
                             [("reserve-model",21,5),("primary-model",18,3)])
            self.assertEqual(db.execute("SELECT count(*) FROM quota_holds").fetchone()[0],0)
        self.assertEqual(self.quota()[2]["remaining"], 200000-47)

    def test_technical_primary_failures_get_one_backup_but_rejections_do_not(self):
        self.provider_pair()
        for failure, retry in [(503, True), (500, True), (408, True), (429, True), ("network", True),
                               (400, False), (401, False), (403, False), (307, False)]:
            with self.subTest(failure=failure):
                primary = Connection(ProviderResponse({}, failure if isinstance(failure,int) else 503))
                if failure == "network":
                    primary.getresponse = lambda: (_ for _ in ()).throw(TimeoutError())
                backup = Connection(ProviderResponse({}, 503))
                self.https.side_effect = [primary, backup]
                status, _, _ = self.request()
                self.assertEqual(len(backup.requests), int(retry))
                self.assertEqual(status, 503 if retry else 502 if failure == 307 else failure)
        self.assertEqual(self.quota()[2]["remaining"], 200000)

    def test_primary_refusal_and_local_quota_do_not_use_backup(self):
        self.provider_pair()
        self.connection.response = ProviderResponse({"status":"completed","output":[{"type":"message","role":"assistant",
            "content":[{"type":"refusal","refusal":"I cannot help with that."}]}],"usage":{"input_tokens":11,"output_tokens":5}})
        status, _, reply = self.request()
        self.assertEqual(status, 200)
        self.assertEqual(len(self.connection.requests), 1)
        self.assertFalse(reply["choices"][0]["message"].get("tool_calls"))
        self.app.settings = replace(self.app.settings, quota_units=10)
        self.assertEqual(self.request()[0], 429)
        self.assertEqual(len(self.connection.requests), 1)

    def test_policy_rejection_is_terminal_even_with_an_availability_status(self):
        self.provider_pair()
        for status, details in [(429, {"code":"safety_identifier_blocked"}), (503, {"type":"content_policy_violation"})]:
            with self.subTest(status=status):
                primary = Connection(ProviderResponse({"error":details}, status))
                backup = Connection(ProviderResponse({}, 502))
                self.https.side_effect = [primary, backup]
                self.assertEqual(self.request()[0], 403)
                self.assertEqual(backup.requests, [])
        self.assertEqual(self.quota()[2]["remaining"], 200000)

    def test_failed_responses_document_can_signal_an_upstream_availability_error(self):
        self.provider_pair()
        primary = Connection(ProviderResponse({"status":"failed","output":[],"error":{"code":"server_error"}}))
        self.https.side_effect = [primary, self.connection]
        self.completion({"prompt_tokens":12,"completion_tokens":9}, content="Backup")
        self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.quota()[2]["remaining"], 200000-21)

    def test_error_status_survives_an_unreadable_provider_error_body(self):
        self.provider_pair()
        for status, expected in [(403,403),(503,200)]:
            response = ProviderResponse({}, status)
            primary = Connection(response)
            self.https.side_effect = [primary,self.connection]
            with patch.object(response,"read1",side_effect=TimeoutError()):
                self.assertEqual(self.request()[0],expected)

    def test_fallback_receives_tool_history_without_openai_private_state(self):
        self.provider_pair()
        reasoning = {"type":"reasoning","id":"rs_example","summary":[],"encrypted_content":"opaque"}
        assistant = {"role":"assistant","content":None,"alfe_reasoning_items":[reasoning],"tool_calls":[
            {"id":"call1","type":"function","function":{"name":"inspect","arguments":"{}"}}]}
        payload = {"messages":[PAYLOAD["messages"][0],assistant,{"role":"tool","tool_call_id":"call1","content":"42"}]}
        primary = Connection(ProviderResponse({}, 503))
        self.https.side_effect = [primary,self.connection]
        self.completion({"prompt_tokens":12,"completion_tokens":9}, content="42")
        self.assertEqual(self.request(payload)[0], 200)
        self.assertIn(reasoning,primary.requests[0][2]["input"])
        forwarded = self.connection.requests[0][2]["messages"]
        self.assertNotIn("alfe_reasoning_items",forwarded[1])
        self.assertEqual(forwarded[1]["tool_calls"][0]["id"],forwarded[2]["tool_call_id"])

    def test_nearly_spent_quota_cannot_inflate_responses_minimum(self):
        self.provider_pair()
        estimated = gateway.estimate_input(gateway.request_payload(PAYLOAD, self.app.settings))
        self.app.settings = replace(self.app.settings, quota_units=estimated+5)
        self.assertEqual(self.request()[0], 429)
        self.assertEqual(self.connection.requests, [])
        self.assertEqual(self.quota()[2]["remaining"], estimated+5)

    def test_provider_settings_reject_partial_backup_or_quota_overrides(self):
        for overrides in ({"AI_FALLBACK_API_KEY":""}, {"AI_API_FORMAT":"wrong"}, {"AI_PRIMARY_TIMEOUT_MS":"90000"},
                          {"AI_FALLBACK_EXTRA_BODY":'{"max_completion_tokens":100000}'},
                          {"AI_EXTRA_BODY":'{"store":true}'}, {"AI_EXTRA_BODY":'{"input":"different"}'}):
            with self.subTest(overrides=overrides), self.assertRaises(ValueError):
                self.provider_pair(**overrides)

    def test_new_install_can_read_its_quota_and_use_the_model_without_approval(self):
        self.app.settings = gateway.Settings.from_env({
            "AI_BASE_URL": "https://provider.invalid/v1", "AI_MODEL": "test", "AI_API_KEY": "test",
        })
        full = {"limit": 200000, "remaining": 200000, "resets_in": 0}
        self.assertEqual(self.quota()[2], full)
        self.assertEqual(self.quota(None)[0], 400)
        self.assertEqual(self.request(payload={})[0], 400)
        with contextlib.closing(self.devices.connect()) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM devices").fetchone()[0], 0)
        self.assertEqual(self.connection.requests, [])
        self.completion({"prompt_tokens": 7, "completion_tokens": 3})
        self.assertEqual(self.request()[0], 200)
        self.app.devices = gateway.DeviceStore(self.path)
        self.assertEqual(self.quota()[2]["remaining"], 199990)
        self.assertEqual(self.quota("b" * 64)[2], full)
        self.completion({"prompt_tokens": 2, "completion_tokens": 1})
        self.assertEqual(self.request(token="b" * 64)[0], 200)
        self.assertEqual(self.quota("b" * 64)[2]["remaining"], 199997)
        self.assertEqual(self.quota()[2]["remaining"], 199990)
        self.assertEqual(len(self.connection.requests), 2)
        self.assertEqual(self.devices.pending(), [])
        self.devices.revoke(CODE)
        self.assertEqual(self.quota()[0], 403)
        self.assertEqual(self.request()[0], 403)
        self.assertEqual(len(self.connection.requests), 2)

    def test_existing_waiting_device_gets_access_on_retry_in_automatic_mode(self):
        self.assertEqual(self.request()[0], 403)
        self.assertEqual(self.devices.pending(), [CODE])
        self.app.settings = gateway.Settings.from_env({
            "AI_BASE_URL": "https://provider.invalid/v1", "AI_MODEL": "test", "AI_API_KEY": "test",
        })
        self.assertEqual(self.quota()[0], 200)
        self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.devices.pending(), [])
        self.assertEqual(len(self.connection.requests), 1)

    def test_simultaneous_automatic_enrollment_keeps_one_durable_identity(self):
        def enroll(_):
            return self.devices.authorize(TOKEN, automatic=True)
        with ThreadPoolExecutor(max_workers=8) as pool:
            self.assertEqual(set(pool.map(enroll, range(16))), {("approved", CODE)})
        with contextlib.closing(self.devices.connect()) as db:
            self.assertEqual(list(db.execute("SELECT code, status FROM devices")), [(CODE, "approved")])

    def test_quota_status_is_private_and_never_opens_a_window_or_registers_a_device(self):
        self.assertEqual(self.quota()[0], 403)
        self.assertEqual(self.devices.pending(), [])
        self.assertEqual(self.quota(None)[0], 400)
        self.approve()
        self.assertEqual(self.quota()[2], {"limit": 200000, "remaining": 200000, "resets_in": 0})
        self.assertEqual(self.devices.usage_report(int(time.time())), [])
        self.devices.revoke(CODE)
        self.assertEqual(self.quota()[0], 403)
        self.assertFalse(self.connection.requests)

    def test_quota_charges_actual_tokens_across_chats_and_restarts_then_resets(self):
        self.app.settings = replace(self.settings, quota_units=1000)
        self.approve()
        other = "b" * 64
        self.devices.approve(self.devices.authorize(other)[1])
        start = 2_000_000_000
        with patch("gateway.time.time", return_value=start):
            self.completion({"prompt_tokens": 700, "completion_tokens": 200})
            self.assertEqual(self.request()[0], 200)
            self.assertEqual(self.quota()[2], {"limit": 1000, "remaining": 100, "resets_in": 10800})
            self.assertEqual(self.quota(other)[2]["remaining"], 1000)
            self.app.devices = gateway.DeviceStore(self.path)
            self.completion({"prompt_tokens": 80, "completion_tokens": 20})
            self.assertEqual(self.request()[0], 200)
            self.assertLess(self.connection.requests[-1][2]["max_tokens"], 100)
        with patch("gateway.time.time", return_value=start + 10799):
            status, headers, reply = self.request()
            self.assertEqual((status, reply["error"]["code"]), (429, 42901))
            self.assertIn("Retry-After: 1", headers)
            self.assertEqual(len(self.connection.requests), 2)
            self.app.settings = replace(self.settings, quota_units=1200)
            self.assertEqual(self.quota()[2]["remaining"], 200)
        with patch("gateway.time.time", return_value=start + 10800):
            self.assertEqual(self.quota()[2], {"limit": 1200, "remaining": 1200, "resets_in": 0})
            self.completion({"prompt_tokens": 80, "completion_tokens": 20})
            self.assertEqual(self.request()[0], 200)
            self.assertEqual(self.quota()[2]["resets_in"], 10800)

    def test_shadow_measurements_do_not_reduce_first_live_budget(self):
        self.approve()
        now = int(time.time())
        with contextlib.closing(self.devices.connect()) as db, db:
            db.execute("INSERT INTO usage_windows(device, starts_at) VALUES (?,?)", (CODE, now - 60))
        self.devices.record_usage(CODE, now - 60, now - 55, "old", (11000, 6400, False))
        self.assertEqual(self.quota()[2], {"limit": self.settings.quota_units, "remaining": self.settings.quota_units, "resets_in": 0})
        self.completion({"prompt_tokens": 10, "completion_tokens": 5})
        self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.quota()[2]["remaining"], self.settings.quota_units - 15)
        with contextlib.closing(self.devices.connect()) as db:
            self.assertEqual(db.execute("SELECT COUNT(*) FROM usage_calls").fetchone()[0], 2)

    def test_failed_calls_release_reservations_and_expensive_requests_can_be_shortened(self):
        self.app.settings = replace(self.settings, quota_units=150)
        self.approve()
        self.connection.response = ProviderResponse({"error": {"code": 1305}}, 429)
        self.assertEqual(self.request()[2]["error"]["code"], 1305)
        self.assertEqual(self.quota()[2]["remaining"], 150)
        too_large = {"messages": [{"role": "user", "content": "x" * 900}]}
        self.assertEqual(self.request(too_large)[2]["error"]["code"], 42902)
        self.assertEqual(len(self.connection.requests), 1)
        self.completion({"prompt_tokens": 50, "completion_tokens": 12})
        self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.quota()[2]["remaining"], 88)

    def test_quota_setting_is_positive_and_adjustable(self):
        env = {"AI_BASE_URL": "https://provider.invalid/v1", "AI_MODEL": "test", "AI_API_KEY": "test"}
        self.assertEqual(gateway.Settings.from_env(dict(env, AI_QUOTA_UNITS="75432")).quota_units, 75432)
        for value in ("0", "-1", "1.5", "typo"):
            with self.assertRaisesRegex(ValueError, "AI_QUOTA_UNITS"):
                gateway.Settings.from_env(dict(env, AI_QUOTA_UNITS=value))

    def completion(self, usage=None, *, content="Done"):
        reply = {"choices": [{"message": {"role": "assistant", "content": content}}]}
        if usage is not None:
            reply["usage"] = usage
        self.connection.response = ProviderResponse(reply)

    def cli(self, *args):
        env = dict(os.environ, ALFE_DEVICE_DB=self.path)
        for key in ("AI_API_KEY", "AI_BASE_URL", "AI_MODEL"):
            env.pop(key, None)
        return subprocess.run([sys.executable, str(Path(__file__).with_name("gateway.py")), *args],
                              env=env, capture_output=True, text=True)

    def test_reset_quota_requires_explicit_valid_target_without_changing_balances(self):
        self.approve()
        now = int(time.time())
        with patch("gateway.time.time", return_value=now):
            hold = self.devices.reserve(CODE, 200000, 10, 100, 90)
        self.devices.record_usage(CODE, hold.window_start, now, "model", (10, 20, False), hold_id=hold.id)
        before = self.devices.quota(CODE, 200000, now)
        for args in ((), ("--device",), ("--device", ""), ("--device", "bad"),
                     ("--device", "A" * 24), ("--device", "f" * 24),
                     ("--device", CODE, "--all"), (CODE,)):
            with self.subTest(args=args):
                result = self.cli("reset-quota", *args)
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertEqual(self.devices.quota(CODE, 200000, now), before)

    def test_reset_one_device_restores_budget_preserves_history_and_other_devices(self):
        self.approve()
        _, other = self.devices.authorize("b" * 64)
        self.devices.approve(other)
        now = int(time.time())
        with patch("gateway.time.time", return_value=now):
            for device in (CODE, other):
                hold = self.devices.reserve(device, 200000, 10, 100, 90)
                self.devices.record_usage(device, hold.window_start, now, "model", (150000, 50000, False), hold_id=hold.id)
        self.devices.add_sample(CODE, "normal", now + 1)
        usage = self.devices.usage_report(now)
        calibration = self.devices.calibration(now + 2000)
        with contextlib.closing(self.devices.connect()) as db:
            approvals = db.execute("SELECT * FROM devices ORDER BY code").fetchall()
        for _ in range(2):
            result = self.cli("reset-quota", "--device", CODE)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(gateway.DeviceStore(self.path).quota(CODE, 200000, now + 50),
                             {"limit": 200000, "remaining": 200000, "resets_in": 0})
            self.assertEqual(self.devices.quota(other, 200000, now)["remaining"], 0)
            self.assertEqual(self.devices.usage_report(now), usage)
            self.assertEqual(self.devices.calibration(now + 2000), calibration)
        with contextlib.closing(self.devices.connect()) as db:
            self.assertEqual(db.execute("SELECT * FROM devices ORDER BY code").fetchall(), approvals)
        with patch("gateway.time.time", return_value=now + 100):
            hold = self.devices.reserve(CODE, 200000, 1, 199999, 90)
        self.assertEqual((hold.window_start, hold.output_cap), (now + 100, 199999))
        self.assertEqual(self.devices.quota(CODE, 200000, now + 100)["resets_in"], 10800)
        self.devices.record_usage(CODE, hold.window_start, now + 100, "model", (1, 4, False), hold_id=hold.id)
        measured = {row["device"]: row for row in self.devices.usage_report(now + 100)}
        self.assertEqual((measured[CODE]["calls"], measured[CODE]["units"], measured[CODE]["starts_at"]),
                         (2, 200005, now))
        self.assertEqual(self.devices.quota(CODE, 200000, now + 100)["remaining"], 199995)
        # Reporting rolls over independently while the shifted quota window is active.
        with patch("gateway.time.time", return_value=now + 10800):
            hold = self.devices.reserve(CODE, 200000, 1, 4, 90)
        self.devices.record_usage(CODE, hold.window_start, now + 10800, "model", (1, 4, False), hold_id=hold.id)
        report = self.devices.usage_report(now + 10800)
        self.assertEqual(len(report), 1)
        [measured] = report
        self.assertEqual((measured["calls"], measured["units"], measured["starts_at"]), (1, 5, now + 10800))
        self.assertEqual(self.devices.quota(CODE, 200000, now + 10800)["remaining"], 199990)

    def test_reset_all_forgives_old_holds_and_late_receipts_even_in_same_second(self):
        self.approve()
        _, other = self.devices.authorize("b" * 64)
        self.devices.revoke(other)
        _, pending = self.devices.authorize("c" * 64)
        now = int(time.time())
        with patch("gateway.time.time", return_value=now):
            old = [self.devices.reserve(device, 200000, 1, 199999, 90) for device in (CODE, other)]
        self.assertEqual(self.cli("reset-quota", "--all").returncode, 0)
        for device, receipt in zip((CODE, other), old):
            with patch("gateway.time.time", return_value=now):
                fresh = self.devices.reserve(device, 200000, 1, 199999, 90)
            # Old pending holds must neither block admission nor become estimated spend.
            self.assertEqual(fresh.output_cap, 199999)
            self.assertEqual(self.devices.quota(device, 200000, now + 151)["remaining"], 0)
            self.devices.release(fresh.id)
            self.assertEqual(self.devices.quota(device, 200000, now + 151)["remaining"], 200000)
            for _ in range(2):
                self.devices.record_usage(device, receipt.window_start, now, "model", (10, 20, False), hold_id=receipt.id)
            self.assertEqual(self.devices.quota(device, 200000, now + 151)["remaining"], 200000)
        measured = {row["device"]: row for row in self.devices.usage_report(now + 151)}
        self.assertEqual([(measured[d]["calls"], measured[d]["units"]) for d in (CODE, other)], [(1, 30), (1, 30)])
        self.assertEqual(self.devices.authorize("b" * 64)[0], "revoked")
        self.assertEqual(self.devices.authorize("c" * 64)[0], "pending")
        self.assertEqual(self.devices.quota(pending, 200000, now)["remaining"], 200000)

    def test_first_request_pending_then_cli_approval_and_revocation(self):
        status, _, reply = self.request()
        self.assertEqual(status, 403)
        self.assertEqual(reply, {"error": {"code": "device_pending", "device_code": CODE}})
        self.assertEqual(self.connection.requests, [])
        pending = self.cli("pending")
        self.assertEqual(pending.returncode, 0, pending.stderr)
        self.assertIn(CODE, pending.stdout)
        self.assertNotIn(TOKEN, pending.stdout)
        self.assertEqual(self.cli("approve", CODE).returncode, 0)
        self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.cli("revoke", CODE).returncode, 0)
        self.assertEqual(self.request()[0], 403)
        self.assertEqual(len(self.connection.requests), 1)
        self.assertEqual(self.cli("pending").stdout.strip(), "")
        for path in Path(self.temp.name).glob("*"):
            self.assertNotIn(TOKEN.encode(), path.read_bytes())

    def test_malformed_device_ids_never_register_or_call_provider(self):
        for token in (None, "", "a" * 63, "A" * 64, "g" * 64, "a" * 65):
            with self.subTest(token=token):
                self.assertEqual(self.request(token=token)[0], 400)
        self.assertEqual(self.devices.pending(), [])
        self.assertEqual(self.connection.requests, [])
        self.assertNotEqual(self.cli("approve", "invalid").returncode, 0)
        self.assertNotEqual(self.cli("approve", "b" * 24).returncode, 0)

    def test_server_chooses_model_endpoint_credentials_and_options(self):
        self.approve()
        self.app.settings = gateway.Settings.from_env({
            "AI_BASE_URL": "https://another.invalid/team/v1/", "AI_MODEL": "new-model",
            "AI_API_KEY": "new-secret", "AI_EXTRA_BODY": '{"thinking":{"type":"disabled"}}',
        })
        payload = dict(PAYLOAD, model="client-model", base_url="http://attacker.invalid", api_key="client-secret",
                       provider="other", stream=True, max_tokens=999999, temperature=2, options={"bad": True})
        status, _, reply = self.request(payload)
        self.assertEqual(status, 200)
        method, path, forwarded, headers = self.connection.requests[0]
        self.assertEqual((method, path), ("POST", "/team/v1/chat/completions"))
        self.assertEqual(forwarded, dict(PAYLOAD, model="new-model", stream=False, temperature=0.1,
                                         max_tokens=4096, thinking={"type": "disabled"}))
        self.assertEqual(headers["Authorization"], "Bearer new-secret")
        self.assertNotIn("X-Alfe-Device", headers)
        self.assertEqual(reply, {"choices": [{"index": 0, "finish_reason": "stop",
                                             "message": {"role": "assistant", "content": "Done"}}]})
        self.assertTrue(self.connection.closed)

    def test_tool_protocol_and_reasoning_round_trip(self):
        self.approve()
        assistant = {"role": "assistant", "content": None, "reasoning_content": "reasoning metadata",
                     "tool_calls": [{"id": "call1", "type": "function", "function": {"name": "inspect", "arguments": "{}"}}]}
        self.connection.response = ProviderResponse({"choices": [{"message": assistant, "finish_reason": "tool_calls"}]})
        payload = {"messages": [PAYLOAD["messages"][0], assistant,
                                {"role": "tool", "tool_call_id": "call1", "content": "{}"}],
                   "tools": [{"type": "function", "function": {"name": "inspect", "description": "Read gear", "parameters": {"type": "object"}}}],
                   "tool_choice": "auto"}
        status, _, reply = self.request(payload)
        self.assertEqual(status, 200)
        self.assertEqual(reply["choices"][0]["message"], assistant)
        forwarded = self.connection.requests[0][2]
        for key, value in payload.items():
            self.assertEqual(forwarded[key], value)

    def test_assistant_text_with_empty_tool_calls_round_trips(self):
        self.approve()
        assistant = {"role": "assistant", "content": "Your gear is ready.", "tool_calls": []}
        self.connection.response = ProviderResponse({"choices": [{"message": assistant, "finish_reason": "stop"}]})
        status, _, reply = self.request({"messages": [PAYLOAD["messages"][0], assistant]})
        self.assertEqual(status, 200)
        self.assertEqual(reply["choices"][0]["message"], assistant)
        self.assertEqual(self.connection.requests[0][2]["messages"][1], assistant)

    def test_assistant_empty_actions_and_malformed_tool_calls_are_rejected(self):
        self.approve()
        for assistant in (
            {"role": "assistant", "content": None, "tool_calls": []},
            {"role": "assistant", "content": None},
            {"role": "assistant", "content": "", "tool_calls": []},
            {"role": "assistant", "content": "Text", "tool_calls": [{}]},
            {"role": "assistant", "content": "Text", "tool_calls": "invalid"},
        ):
            with self.subTest(assistant=assistant):
                self.assertEqual(self.request({"messages": [assistant]})[0], 400)
                self.connection.response = ProviderResponse({"choices": [{"message": assistant, "finish_reason": "tool_calls"}]})
                self.assertEqual(self.request()[0], 502)

    def test_provider_tool_finish_reason_requires_an_actual_tool_call(self):
        self.approve()
        self.connection.response = ProviderResponse({"choices": [{"message": {
            "role": "assistant", "content": "Text", "tool_calls": []}, "finish_reason": "tool_calls"}]})
        self.assertEqual(self.request()[0], 502)

    def test_upstream_tool_call_without_id_keeps_desktop_id_assignment_possible(self):
        self.approve()
        self.connection.response = ProviderResponse({"choices": [{"message": {
            "role": "assistant", "content": None, "tool_calls": [{"type": "function", "function": {
                "name": "inspect", "arguments": {"slot": "head"}}}]}, "finish_reason": "tool_calls"}]})
        status, _, reply = self.request()
        self.assertEqual(status, 200)
        self.assertEqual(reply["choices"][0]["message"]["tool_calls"], [{"type": "function", "function": {
            "name": "inspect", "arguments": '{"slot":"head"}'}}])

    def test_request_object_tool_arguments_are_normalized(self):
        self.approve()
        assistant = {"role": "assistant", "content": None, "tool_calls": [{"id": "alfe_0_0", "type": "function",
                     "function": {"name": "inspect", "arguments": {"slot": "head"}}}]}
        payload = {"messages": [assistant, {"role": "tool", "tool_call_id": "alfe_0_0", "content": "{}"}]}
        self.assertEqual(self.request(payload)[0], 200)
        forwarded = self.connection.requests[0][2]["messages"]
        self.assertEqual(forwarded[0]["tool_calls"][0]["function"]["arguments"], '{"slot":"head"}')
        self.assertEqual(forwarded[0]["tool_calls"][0]["id"], "alfe_0_0")
        self.assertEqual(forwarded[1]["tool_call_id"], "alfe_0_0")

    def test_request_tool_results_and_assistant_calls_require_nonempty_string_ids(self):
        self.approve()
        for bad_id in (None, "", 23, []):
            with self.subTest(bad_id=bad_id):
                result = {"role": "tool", "content": "{}", "tool_call_id": bad_id}
                self.assertEqual(self.request({"messages": [result]})[0], 400)
                assistant = {"role": "assistant", "content": None, "tool_calls": [{"id": bad_id,
                             "type": "function", "function": {"name": "inspect", "arguments": "{}"}}]}
                self.assertEqual(self.request({"messages": [assistant]})[0], 400)
        self.assertEqual(self.connection.requests, [])

    def test_provider_errors_keep_status_retry_and_numeric_code_only(self):
        self.approve()
        for code, expected in (("1305", "1305"), (1305, 1305), ("1305 secret", "upstream_error")):
            self.connection.response = ProviderResponse({"error": {"code": code, "message": "server-secret provider model"}},
                                                       429, {"Retry-After": "12", "X-Provider": "private"})
            status, headers, reply = self.request()
            self.assertEqual(status, 429)
            self.assertIn("Retry-After: 12", headers)
            self.assertEqual(reply, {"error": {"code": expected}})
            self.assertNotIn("private", headers)

    def test_redirect_is_not_followed_or_exposed(self):
        self.approve()
        self.connection.response = ProviderResponse(b"secret", 307, {"Location": "https://secret.invalid"})
        status, headers, reply = self.request()
        self.assertEqual(status, 502)
        self.assertNotIn("Location", headers)
        self.assertEqual(len(self.connection.requests), 1)
        self.assertNotIn("secret", json.dumps(reply))

    def test_request_validation_and_body_limits(self):
        self.approve()
        for payload in ({}, [], {"messages": []}, {"messages": [{"role": "user", "content": [{"type": "image_url"}]}]}):
            self.assertEqual(self.request(payload)[0], 400)
        self.assertEqual(self.request(raw=b"{")[0], 400)
        self.assertEqual(self.request(headers={"Content-Length": str(2 * 1024 * 1024 + 1)})[0], 413)
        self.assertEqual(self.request(headers={"Transfer-Encoding": "chunked"})[0], 400)
        self.assertEqual(self.connection.requests, [])

    def test_provider_malformed_and_oversized_responses_are_safe(self):
        self.approve()
        for body in (b"secret", b"x" * (2 * 1024 * 1024 + 1), {"choices": []}):
            self.connection.response = ProviderResponse(body)
            status, _, reply = self.request()
            self.assertEqual(status, 502)
            self.assertNotIn("secret", json.dumps(reply))

    def test_pending_storage_is_bounded_and_existing_approvals_survive(self):
        self.devices = gateway.DeviceStore(self.path, max_pending=2)
        self.app.devices = self.devices
        self.approve()
        for value, expected in (("b", 403), ("c", 403), ("d", 503), ("e", 503)):
            self.assertEqual(self.request(token=value * 64)[0], expected)
        self.assertLessEqual(len(self.devices.pending()), 2)
        self.assertEqual(self.request()[0], 200)

    def test_capacity_reply_has_no_unregistered_approval_code_and_recovers(self):
        self.app.devices = gateway.DeviceStore(self.path, max_pending=1)
        self.assertEqual(self.request()[0], 403)
        status, headers, reply = self.request(token="b" * 64)
        self.assertEqual(status, 503)
        self.assertEqual(reply, {"error": {"code": "device_capacity"}})
        self.assertIn("Retry-After: 60", headers)
        self.assertEqual(self.devices.pending(), [CODE])
        self.assertEqual(self.connection.requests, [])
        self.devices.approve(CODE)
        status, _, reply = self.request(token="b" * 64)
        self.assertEqual(status, 403)
        self.assertEqual(reply["error"]["code"], "device_pending")
        self.assertIn(reply["error"]["device_code"], self.devices.pending())

    def test_expired_pending_registration_releases_capacity(self):
        self.app.devices = gateway.DeviceStore(self.path, max_pending=1)
        with patch("gateway.time.time", return_value=100):
            self.assertEqual(self.request()[0], 403)
        with patch("gateway.time.time", return_value=100 + 31 * 86400):
            status, _, reply = self.request(token="b" * 64)
        self.assertEqual(status, 403)
        self.assertEqual(self.devices.pending(), [reply["error"]["device_code"]])
        self.assertNotIn(CODE, self.devices.pending())

    def test_settings_reject_unsafe_endpoint_and_reserved_extra_body(self):
        for url in ("http://provider.invalid", "https://user:pass@provider.invalid", "https://provider.invalid?key=x", "https://provider.invalid/#x"):
            with self.assertRaises(ValueError):
                gateway.Settings.from_env({"AI_BASE_URL": url, "AI_API_KEY": "test", "AI_MODEL": "test"})
        with self.assertRaises(ValueError):
            gateway.Settings.from_env({"AI_BASE_URL": "https://provider.invalid", "AI_API_KEY": "test", "AI_MODEL": "test",
                                       "AI_EXTRA_BODY": '{"model":"override"}'})

    def test_slow_provider_cannot_extend_total_read_deadline(self):
        self.approve()
        with patch("gateway.time.monotonic", side_effect=[100, 191, 192, 193]):
            status, _, reply = self.request()
        self.assertEqual(status, 504)
        self.assertEqual(reply, {"error": {"code": "upstream_timeout"}})
        self.assertTrue(self.connection.closed)

    def test_provider_timeout_or_network_failure_never_retries_or_leaks_details(self):
        self.approve()
        for failure, expected in ((TimeoutError("server-secret"), 504), (OSError("server-secret"), 502)):
            with patch.object(self.connection, "getresponse", side_effect=failure):
                status, _, reply = self.request()
            self.assertEqual(status, expected)
            self.assertNotIn("server-secret", json.dumps(reply))
        self.assertEqual(len(self.connection.requests), 2)

    def test_concurrent_registration_is_bounded_and_approval_durable(self):
        devices = gateway.DeviceStore(self.path, max_pending=4)
        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(devices.authorize, [f"{index:064x}" for index in range(32)]))
        self.assertEqual(len(devices.pending()), 4)
        code = devices.pending()[0]
        devices.approve(code)
        self.assertNotIn(code, gateway.DeviceStore(self.path).pending())
        with ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(devices.authorize, [f"{index:064x}" for index in range(32)]))
        self.assertNotIn(code, gateway.DeviceStore(self.path).pending())

    def test_revocation_during_body_read_prevents_forwarding(self):
        self.approve()
        original_read = io.BytesIO.read
        devices = self.devices

        class RevokingInput(io.BytesIO):
            def read(self, n=-1):
                devices.revoke(CODE)
                return original_read(self, n)

        original_socket = Socket.__init__

        def revoking_socket(sock, data):
            original_socket(sock, data)
            sock.input = RevokingInput(data)

        with patch.object(Socket, "__init__", revoking_socket):
            status, _, reply = self.request()
        self.assertEqual(status, 403)
        self.assertEqual(reply["error"]["code"], "device_revoked")
        self.assertEqual(self.connection.requests, [])

    def test_usage_counts_real_successes_across_chats_without_charging_failed_retries(self):
        self.approve()
        self.connection.response = ProviderResponse({"error": {"code": 1305}}, 429)
        self.assertEqual(self.request()[0], 429)
        for content in ("first chat", "a different chat"):
            self.completion({"prompt_tokens": 40, "completion_tokens": 9, "total_tokens": 49,
                             "completion_tokens_details": {"reasoning_tokens": 6}})
            status, _, reply = self.request({"messages": [{"role": "user", "content": content}],
                                             "usage": {"prompt_tokens": 100000}})
            self.assertEqual(status, 200)
            self.assertEqual(set(reply), {"choices"})
        self.connection.response = ProviderResponse({"choices": [],
                                                     "usage": {"prompt_tokens": 1, "completion_tokens": 1}})
        self.assertEqual(self.request()[0], 502)
        self.assertEqual(self.request(token="b" * 64)[0], 403)
        report = self.cli("usage")
        self.assertEqual(report.returncode, 0, report.stderr)
        [window] = json.loads(report.stdout)
        self.assertEqual(window["device"], CODE)
        self.assertEqual((window["calls"], window["input"], window["output"], window["estimated_calls"]),
                         (2, 80, 18, 0))
        self.assertEqual(window["resets_at"] - window["starts_at"], 3 * 3600)
        for path in Path(self.temp.name).glob("*"):
            for value in (b"first chat", b"a different chat", TOKEN.encode(), b"server-secret"):
                self.assertNotIn(value, path.read_bytes())

    def test_missing_usage_estimates_actual_unicode_messages_tools_and_outputs(self):
        self.approve()
        for usage, content in [(None, "крит"), ({"prompt_tokens": False, "completion_tokens": -8}, "крит")]:
            self.completion(usage, content=content)
            self.assertEqual(self.request({"messages": [{"role": "user", "content": "крит"}]})[0], 200)
        first = json.loads(self.cli("usage").stdout)[0]
        self.assertEqual((first["calls"], first["estimated_calls"]), (2, 2))
        self.assertGreater(first["input"], 0)
        self.assertGreater(first["output"], 0)
        self.completion({"prompt_tokens": 410}, content="a" * 800)
        self.assertEqual(self.request()[0], 200)
        second = json.loads(self.cli("usage").stdout)[0]
        self.assertEqual(second["input"] - first["input"], 410)
        self.assertGreaterEqual(second["output"] - first["output"], 200)
        self.assertEqual(second["estimated_calls"], 3)
        self.completion({"total_tokens": 105, "completion_tokens": 5})
        self.assertEqual(self.request()[0], 200)
        third = json.loads(self.cli("usage").stdout)[0]
        self.assertEqual((third["input"] - second["input"], third["output"] - second["output"]), (100, 5))
        self.assertEqual(third["estimated_calls"], 3)
        self.completion()
        self.assertEqual(self.request(dict(PAYLOAD, tools=[{"type": "function", "function": {
            "name": "item_stats", "description": "x" * 1200, "parameters": {"type": "object"}}}]))[0], 200)
        fourth = json.loads(self.cli("usage").stdout)[0]
        self.assertGreaterEqual(fourth["input"] - third["input"], 300)

    def test_parallel_calls_share_window_and_late_reply_stays_in_its_original_window(self):
        self.approve()
        first = 2_000_000_000
        other_token = "b" * 64
        _, other = self.devices.authorize(other_token)
        self.devices.approve(other)
        def reserve(device):
            return self.devices.reserve(device, 60000, 25, 100, 90)
        def finish_hold(device, hold, usage):
            self.devices.record_usage(device, hold.window_start, hold.started_at, "model", usage, hold_id=hold.id)
        with patch("gateway.time.time", return_value=first):
            self.devices.release(reserve(CODE).id)
        def finish(_):
            finish_hold(CODE, reserve(CODE), (7, 3, False))
        with patch("gateway.time.time", return_value=first + 1), ThreadPoolExecutor(max_workers=8) as pool:
            list(pool.map(finish, range(16)))
        with patch("gateway.time.time", return_value=first + 10799):
            late = reserve(CODE)
            self.assertEqual(late.window_start, first)
        with patch("gateway.time.time", return_value=first + 100):
            self.assertEqual(reserve(other).window_start, first + 100)
        old = self.devices.usage_report(first + 10799)
        windows = {w["device"]: w for w in old}
        self.assertEqual(windows[CODE]["units"], 160)
        self.assertEqual(windows[other]["units"], 0)
        with patch("gateway.time.time", return_value=first + 10800):
            new = reserve(CODE)
        self.assertEqual(new.window_start, first + 10800)
        finish_hold(CODE, late, (25, 4, False))
        finish_hold(CODE, new, (12, 3, False))
        finish_hold(CODE, new, (12, 3, False))
        self.assertEqual(self.devices.quota(CODE, 60000, first + 10800)["remaining"], 59985)
        after = {w["device"]: w for w in gateway.DeviceStore(self.path).usage_report(first + 10801)}
        self.assertEqual((after[CODE]["units"], after[CODE]["calls"]), (15, 1))
        self.assertEqual(after[other]["resets_at"], first + 10900)
        self.assertEqual(self.devices.usage_report(first + 21600), [])

    def test_budget_storage_failure_prevents_forwarding_but_preserves_a_completed_reply(self):
        self.approve()
        self.app.settings = replace(self.settings, quota_units=800)
        start = 2_000_000_000
        with patch.object(self.devices, "reserve", side_effect=gateway.sqlite3.OperationalError("locked")):
            self.assertEqual(self.request()[0], 503)
        self.assertFalse(self.connection.requests)
        self.completion({"prompt_tokens": 10, "completion_tokens": 5})
        with patch("gateway.time.time", return_value=start), patch.object(
                self.devices, "record_usage", side_effect=gateway.sqlite3.OperationalError("locked")):
            status, _, reply = self.request()
        self.assertEqual(status, 200)
        self.assertEqual(reply["choices"][0]["message"]["content"], "Done")
        self.assertEqual(len(self.connection.requests), 1)
        with patch("gateway.time.time", return_value=start + 180):
            self.assertEqual(self.quota()[2]["remaining"], 0)
            self.assertEqual(self.request()[2]["error"]["code"], 42901)
        self.assertEqual(len(self.connection.requests), 1)
        self.assertEqual(self.devices.quota(CODE, 800, start + 10800)["remaining"], 800)

    def test_a_transient_settlement_failure_charges_the_actual_usage_without_resending(self):
        self.approve()
        self.completion({"prompt_tokens": 70, "completion_tokens": 34})
        settle = self.devices.record_usage
        attempts = []
        def lock_once(*args, **kwargs):
            attempts.append(1)
            if len(attempts) == 1:
                raise gateway.sqlite3.OperationalError("locked")
            return settle(*args, **kwargs)
        with patch.object(self.devices, "record_usage", side_effect=lock_once):
            self.assertEqual(self.request()[0], 200)
        self.assertEqual(self.quota()[2]["remaining"], self.settings.quota_units - 104)
        self.assertEqual(len(self.connection.requests), 1)

    def test_pending_calls_cannot_claim_the_same_balance_and_late_receipts_settle_once(self):
        def reserve(_):
            try:
                return self.devices.reserve(CODE, 100, 20, 80, 90)
            except gateway.QuotaDenied as e:
                return e.code
        start = 2_000_000_000
        with patch("gateway.time.time", return_value=start), ThreadPoolExecutor(max_workers=8) as pool:
            results = list(pool.map(reserve, range(8)))
        self.assertEqual(results.count(42903), 7)
        self.assertEqual(self.devices.quota(CODE, 100, start)["remaining"], 100)
        with patch("gateway.time.time", return_value=start + 180):
            self.assertEqual(reserve(None), 42901)
            hold = next(h for h in results if not isinstance(h, int))
            for _ in range(2):
                self.devices.record_usage(CODE, start, start, "model", (20, 5, False), hold_id=hold.id)
            self.assertEqual(self.devices.quota(CODE, 100, start + 180)["remaining"], 75)
            self.assertNotIsInstance(reserve(None), int)

    def test_usage_with_total_only_counts_reported_total_and_distinguishes_computation_from_payload(self):
        self.approve()
        self.completion({"total_tokens": 127}, content="a short reply")
        self.assertEqual(self.request()[0], 200)
        measured = json.loads(self.cli("usage").stdout)[0]
        self.assertEqual(measured["units"], 127)
        self.assertEqual(measured["estimated_calls"], 1)
        self.assertGreater(measured["input"], 0)
        self.assertGreater(measured["output"], 0)

    def test_usage_accepts_provider_input_output_names_and_ignores_nested_breakdowns(self):
        self.approve()
        self.completion({"input_tokens": 781, "output_tokens": 55,
                         "output_tokens_details": {"reasoning_tokens": 52}})
        self.assertEqual(self.request()[0], 200)
        measured = json.loads(self.cli("usage").stdout)[0]
        self.assertEqual((measured["input"], measured["output"], measured["estimated_calls"]), (781, 55, 0))

    def test_calibration_compares_completed_device_sessions_within_one_model(self):
        self.approve()
        _, other = self.devices.authorize("b" * 64)
        self.devices.approve(other)
        start = int(time.time()) + 10
        sessions = [(CODE, "normal", 0, 100), (other, "normal", 0, 501),
                    (CODE, "refit", 1800, 220), (other, "refit", 1800, 380)]
        for device, kind, offset, units in sessions:
            at = start + offset
            self.devices.add_sample(device, kind, at)
            self.devices.record_usage(device, start, at, "model-A", (units - 10, 10, False))
        # A long-running call belongs to the interval in which the user started it.
        self.devices.record_usage(CODE, start, start + 3000, "model-A", (10000, 25, False))
        self.devices.add_sample(CODE, "normal", start + 3000)
        self.devices.record_usage(CODE, start, start + 3100, "model-B", (7000, 15, False))
        self.devices.add_sample(other, "refit", start + 3000)  # No calls on this PC.
        self.devices.add_sample(other, "normal", start + 6000)
        self.devices.record_usage(other, start, start + 6000, "model-B", (100, 4, True))
        pending = self.devices.calibration(start + 1799)
        self.assertEqual(pending["models"], {})
        self.assertTrue(all(s["status"] in {"active", "scheduled"} for s in pending["samples"]))
        report = gateway.DeviceStore(self.path).calibration(start + 9000)
        self.assertEqual(report["models"]["model-A"]["budget"], 301)
        self.assertEqual(report["models"]["model-A"]["samples"], {"normal": 2, "refit": 2})
        self.assertIsNone(report["models"]["model-B"]["budget"])
        statuses = sorted(s["status"] for s in report["samples"])
        self.assertEqual(statuses, ["complete"] * 5 + ["empty", "mixed_models"])
        measured = next(s for s in report["samples"] if s["device"] == other and s["starts_at"] == start + 6000)
        self.assertEqual((measured["input"], measured["output"], measured["estimated_calls"]), (100, 4, 1))

    def test_sample_command_is_durable_and_prevents_overlapping_measurements(self):
        self.approve()
        result = self.cli("sample", CODE, "normal")
        self.assertEqual(result.returncode, 0, result.stderr)
        window = json.loads(result.stdout)
        self.assertEqual(window["ends_at"] - window["starts_at"], 30 * 60)
        report = self.cli("calibration")
        self.assertEqual(report.returncode, 0, report.stderr)
        [sample] = json.loads(report.stdout)["samples"]
        self.assertEqual((sample["status"], sample["device"]), ("active", CODE))
        self.assertNotEqual(self.cli("sample", CODE, "refit").returncode, 0)
        for start in ("bad date", "2026-12-05T05:30:00", "2000-12-05T05:30:00Z"):
            self.assertNotEqual(self.cli("sample", CODE, "refit", "--start", start).returncode, 0)
        self.assertNotEqual(self.cli("sample", "f" * 24, "normal").returncode, 0)
        self.devices.add_sample(CODE, "normal", window["starts_at"])
        self.assertEqual(len(self.devices.calibration(int(time.time()))["samples"]), 1)

    def test_active_beta_clients_supply_calibration_without_manual_markers(self):
        self.approve()
        other_token = "b" * 64
        _, other = self.devices.authorize(other_token)
        self.devices.approve(other)
        start = (int(time.time()) // 300 + 1) * 300
        for token in (TOKEN, other_token):
            for block in range(10):
                tool = "prepare_requested_build" if block < 4 else "read_character"
                payload = dict(PAYLOAD, tools=[{"type": "function", "function": {
                    "name": tool, "parameters": {"type": "object"}}}])
                with patch("gateway.time.time", return_value=start + block * 300 + 10):
                    self.completion({"prompt_tokens": 80 if block < 4 else 30, "completion_tokens": 10})
                    self.assertEqual(self.request(payload, token=token)[0], 200)
        self.assertEqual(self.devices.calibration(start + 1199)["samples"], [])
        report = self.devices.calibration(start + 3000)
        self.assertEqual(report["models"]["operator-model"]["budget"], 360)
        self.assertEqual(sorted((s["source"], s["kind"], s["calls"]) for s in report["samples"]),
                         [("auto", "normal", 6)] * 2 + [("auto", "refit", 4)] * 2)
        # A known session replaces all overlapping automatic samples on the same PC.
        self.devices.add_sample(CODE, "normal", start)
        report = self.devices.calibration(start + 3000)
        self.assertEqual(sorted((s["source"], s["kind"]) for s in report["samples"] if s["device"] == CODE),
                         [("marked", "normal")])
        self.assertEqual(len([s for s in report["samples"] if s["device"] == other]), 2)


if __name__ == "__main__":
    unittest.main()
