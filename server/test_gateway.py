"""Offline gateway contract tests: no sockets or provider credentials required."""
import contextlib
from concurrent.futures import ThreadPoolExecutor
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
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

    def request(self, payload=PAYLOAD, token=TOKEN, path="/v1/turn", headers=None, raw=None):
        body = json.dumps(payload).encode() if raw is None else raw
        fields = {"Host": "localhost", "Content-Type": "application/json", "Content-Length": str(len(body))}
        if token is not None:
            fields["X-Alfe-Device"] = token
        fields.update(headers or {})
        wire = f"POST {path} HTTP/1.1\r\n".encode()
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

    def cli(self, *args):
        env = dict(os.environ, ALFE_DEVICE_DB=self.path)
        for key in ("AI_API_KEY", "AI_BASE_URL", "AI_MODEL"):
            env.pop(key, None)
        return subprocess.run([sys.executable, str(Path(__file__).with_name("gateway.py")), *args],
                              env=env, capture_output=True, text=True)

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


if __name__ == "__main__":
    unittest.main()
