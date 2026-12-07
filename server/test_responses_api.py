"""Offline Responses wire-format contracts; no provider credentials or sockets."""
import copy
import json
import unittest

try:
    import responses_api
except ImportError:
    responses_api = None


def canonical(messages=None, **extra):
    return {"model": "ignored", "messages": messages or [{"role": "user", "content": "Preview"}],
            "stream": False, "temperature": 0.1, "max_tokens": 4096, **extra}


def response(output, **extra):
    return {"id": "resp_test", "status": "completed", "output": output,
            "usage": {"input_tokens": 21, "output_tokens": 8, "total_tokens": 29,
                      "output_tokens_details": {"reasoning_tokens": 3}}, **extra}


def call(call_id="call_a", arguments='{"rating":300}', **extra):
    return {"type": "function_call", "id": "fc_test", "call_id": call_id,
            "name": "preview", "arguments": arguments, "status": "completed", **extra}


def output_text(text="Ready"):
    return {"type": "message", "role": "assistant", "status": "completed", "id": "msg_test",
            "content": [{"type": "output_text", "text": text, "annotations": []}]}


REASONING = {"type": "reasoning", "id": "rs_test", "summary": [],
             "encrypted_content": "opaque-openai-ciphertext"}


class ResponsesTests(unittest.TestCase):
    def setUp(self):
        self.assertIsNotNone(responses_api, "Responses adapter is not implemented")

    def request(self, value=None, extra=None, cap=64):
        return responses_api.request_payload(value or canonical(), "operator-model", extra or {}, cap)

    def test_request_uses_stateless_responses_fields_and_held_cap(self):
        value = canonical([{"role": "system", "content": "Local rules"},
                           {"role": "developer", "content": "Use tools"},
                           {"role": "user", "content": "Preview"}])
        before = copy.deepcopy(value)
        result = self.request(value, {"reasoning": {"effort": "medium"}}, cap=28)
        self.assertEqual(result, {"model": "operator-model", "store": False, "stream": False,
                                 "input": value["messages"], "max_output_tokens": 28,
                                 "include": ["reasoning.encrypted_content"],
                                 "reasoning": {"effort": "medium"}})
        self.assertEqual(value, before)

    def test_caps_below_service_minimum_are_rejected_without_increasing_hold(self):
        for cap in (0, 1, 15, True, 16.5):
            with self.subTest(cap=cap), self.assertRaises((ValueError, TypeError)):
                self.request(cap=cap)
        self.assertEqual(self.request(cap=16)["max_output_tokens"], 16)

    def test_operator_options_cannot_override_stateless_or_budget_boundaries(self):
        result = self.request(extra={"store": True, "stream": True, "max_output_tokens": 9999,
                                     "max_tokens": 9999, "temperature": 0.5,
                                     "include": ["reasoning.encrypted_content"],
                                     "input": "replace", "model": "replace",
                                     "previous_response_id": "resp_old", "conversation": "conv_old"})
        self.assertFalse(result["store"])
        self.assertFalse(result["stream"])
        self.assertEqual(result["max_output_tokens"], 64)
        self.assertEqual(result["model"], "operator-model")
        self.assertEqual(result["input"], [{"role": "user", "content": "Preview"}])
        self.assertNotIn("previous_response_id", result)
        self.assertNotIn("conversation", result)
        self.assertNotIn("max_tokens", result)
        self.assertEqual(result["temperature"], 0.5)

    def test_function_tools_flatten_and_explicit_choice_converts(self):
        value = canonical(tools=[{"type": "function", "function": {"name": "preview",
                          "description": "Preview gear", "parameters": {"type": "object"},
                          "strict": True}}],
                          tool_choice={"type": "function", "function": {"name": "preview"}})
        result = self.request(value)
        self.assertEqual(result["tools"], [{"type": "function", "name": "preview",
                         "description": "Preview gear", "parameters": {"type": "object"},
                         "strict": False}])
        self.assertEqual(result["tool_choice"], {"type": "function", "name": "preview"})
        for choice in ("auto", "none", "required"):
            self.assertEqual(self.request(canonical(tool_choice=choice))["tool_choice"], choice)

    def test_closed_required_singleton_object_removes_redundant_object_enum(self):
        parameters = {"type": "object", "properties": {
            "nested": {"type": "object", "properties": {"rating": {"type": "integer", "enum": [300]}},
                       "required": ["rating"], "additionalProperties": False, "enum": [{"rating": 300}]}},
            "required": ["nested"], "additionalProperties": False, "enum": [{"nested": {"rating": 300}}]}
        before = copy.deepcopy(parameters)
        normalized = self.parameters(parameters)
        self.assertNotIn("enum", normalized)
        self.assertNotIn("enum", normalized["properties"]["nested"])
        self.assertEqual(normalized["properties"]["nested"]["properties"]["rating"]["enum"], [300])
        self.assertEqual(parameters, before)

    def parameters(self, parameters):
        return self.request(canonical(tools=[{"type": "function", "function": {
            "name": "preview", "parameters": parameters}}]))["tools"][0]["parameters"]

    def test_rust_mixed_array_stays_exact_in_length_order_and_values(self):
        parameters = {"type": "array", "items": {"anyOf": [
            {"type": "integer", "enum": [300]}, {"type": "integer", "enum": [318]}]},
            "enum": [[300, 318]]}
        normalized = self.parameters(parameters)
        self.assertEqual(normalized, {"type": "array", "prefixItems": [
            {"type": "integer", "enum": [300]}, {"type": "integer", "enum": [318]}],
            "minItems": 2, "maxItems": 2})

    def test_rust_array_of_objects_and_empty_array_preserve_exact_values(self):
        fixed_object = {"type": "object", "properties": {"rating": {"type": "integer", "enum": [318]}},
                        "required": ["rating"], "additionalProperties": False, "enum": [{"rating": 318}]}
        normalized = self.parameters({"type": "array", "items": {"anyOf": [fixed_object]},
                                      "enum": [[{"rating": 318}]]})
        self.assertNotIn("enum", normalized["prefixItems"][0])
        self.assertEqual(normalized["prefixItems"][0]["additionalProperties"], False)
        self.assertEqual(self.parameters({"type": "array", "items": {"anyOf": []}, "enum": [[]]}),
                         {"type": "array", "prefixItems": [], "minItems": 0, "maxItems": 0})

    def test_generic_schemas_keep_optional_fields_composite_enums_and_defaults(self):
        for parameters in (
            {"type": "object", "properties": {"rating": {"type": "integer"}},
             "enum": [{"rating": 300}]},
            {"type": "object", "properties": {"rating": {"type": "integer", "enum": [300]}},
             "required": [], "additionalProperties": False, "enum": [{"rating": 300}]},
            {"type": "array", "items": {"type": "integer"}, "enum": [[300, 318]]},
            {"type": "object", "properties": {"enum": {"type": "string"}},
             "default": {"type": "object", "enum": [{"rating": 300}]}},
            {"type": "object", "properties": {"rating": {"type": "integer", "enum": [300]}},
             "required": ["rating"], "additionalProperties": False, "enum": [{"rating": 318}]},
        ):
            with self.subTest(parameters=parameters):
                self.assertEqual(self.parameters(parameters), parameters)

    def test_generic_array_alternatives_are_not_mistaken_for_rust_fixed_children(self):
        # Both array positions can use the second alternative. Assigning the
        # alternatives positionally would incorrectly reject a valid [300,300].
        parameters = {"type": "array", "items": {"anyOf": [
            {"type": "string", "enum": [300]}, {"type": "integer", "enum": [300]}]},
            "enum": [[300, 300]]}
        self.assertEqual(self.parameters(parameters), parameters)

    def test_multiple_tool_rounds_replay_encrypted_reasoning_calls_and_outputs(self):
        first = responses_api.completion(response([REASONING, call()]))["choices"][0]["message"]
        second_reasoning = {**REASONING, "id": "rs_second", "encrypted_content": "second-ciphertext"}
        second = responses_api.completion(response([second_reasoning, call("call_b", '{"rating":318}')]))["choices"][0]["message"]
        result = self.request(canonical([
            {"role": "user", "content": "Preview"}, first,
            {"role": "tool", "tool_call_id": "call_a", "content": "first result"}, second,
            {"role": "tool", "tool_call_id": "call_b", "content": "second result"}]))
        self.assertEqual(result["input"], [
            {"role": "user", "content": "Preview"}, REASONING,
            {"type": "function_call", "call_id": "call_a", "name": "preview", "arguments": '{"rating":300}'},
            {"type": "function_call_output", "call_id": "call_a", "output": "first result"},
            second_reasoning,
            {"type": "function_call", "call_id": "call_b", "name": "preview", "arguments": '{"rating":318}'},
            {"type": "function_call_output", "call_id": "call_b", "output": "second result"}])

    def test_other_provider_private_reasoning_is_never_forwarded(self):
        result = self.request(canonical([{"role": "assistant", "content": "Ready",
                                        "reasoning": "private", "reasoning_content": "private"}]))
        self.assertEqual(result["input"], [{"role": "assistant", "content": "Ready"}])

    def test_reasoning_records_only_preserve_standard_encrypted_fields(self):
        supplied = [{**REASONING, "status": "completed", "content": [{"type": "reasoning_text", "text": "private"}],
                     "private": "drop", "summary": [{"type": "summary_text", "text": "Summary", "extra": True}]}]
        self.assertEqual(responses_api.reasoning_items(supplied), [{**REASONING, "status": "completed",
                         "summary": [{"type": "summary_text", "text": "Summary"}]}])
        for invalid in (None, {}, ["opaque"], [{**REASONING, "type": "function_call"}],
                        [{**REASONING, "encrypted_content": ""}], [{**REASONING, "summary": "private"}],
                        [{**REASONING, "id": 3}], [{**REASONING, "status": "in_progress"}]):
            with self.subTest(invalid=invalid), self.assertRaises((ValueError, TypeError)):
                responses_api.reasoning_items(invalid)

    def test_text_and_multiple_calls_return_chat_shape_and_actual_usage(self):
        result = responses_api.completion(response([REASONING, output_text("One"), output_text("Two"),
                                                    call(), call("call_b", '{ "rating": 318 }')]))
        self.assertEqual(result["usage"], {"prompt_tokens": 21, "completion_tokens": 8, "total_tokens": 29})
        choice = result["choices"][0]
        self.assertEqual(choice["finish_reason"], "tool_calls")
        self.assertEqual(choice["message"]["content"], "OneTwo")
        self.assertEqual(choice["message"]["tool_calls"], [
            {"type": "function", "id": "call_a", "function": {"name": "preview", "arguments": '{"rating":300}'}},
            {"type": "function", "id": "call_b", "function": {"name": "preview", "arguments": '{ "rating": 318 }'}}])
        self.assertEqual(choice["message"]["alfe_reasoning_items"], [REASONING])

    def test_text_only_reply_completes_normally(self):
        choice = responses_api.completion(response([output_text()]))["choices"][0]
        self.assertEqual(choice, {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": "Ready"}})

    def test_refusal_filtering_and_incomplete_never_return_mutating_calls(self):
        fixtures = [
            (response([call(), {"type": "message", "role": "assistant", "status": "completed", "content": [
                {"type": "refusal", "refusal": "Cannot do that"}]}]), "content_filter", "Cannot do that"),
            (response([call(), output_text("Partial")], status="incomplete", incomplete_details={"reason": "max_output_tokens"}), "length", "Partial"),
            (response([call()], status="incomplete", incomplete_details={"reason": "content_filter"}), "content_filter", None),
            (response([call(status="incomplete")]), "length", None),
            (response([{**REASONING, "status": "in_progress"}, call()]), "length", None),
        ]
        for supplied, reason, content in fixtures:
            with self.subTest(reason=reason):
                choice = responses_api.completion(supplied)["choices"][0]
                self.assertEqual(choice["finish_reason"], reason)
                self.assertNotIn("tool_calls", choice["message"])
                if content is not None:
                    self.assertIn(content, choice["message"]["content"])
                self.assertTrue(choice["message"]["content"])

    def test_malformed_provider_data_is_rejected(self):
        fixtures = [None, {}, response("bad"), response([{}]), response([call(arguments="{")]),
                    response([call(arguments="[]")]), response([call(arguments='{"x":NaN}')]),
                    response([call(arguments='{"x":1e999}')]),
                    response([call(arguments='{"rating":300,"rating":318}')]),
                    response([call(call_id="")]), response([call(), call()]),
                    response([output_text(42)]), response([], status="failed"), response([]),
                    response([output_text()], usage={"input_tokens": True, "output_tokens": 2}),
                    response([output_text()], usage={"input_tokens": 2, "output_tokens": -1}),
                    response([output_text()], usage={"input_tokens": 2}),
                    response([output_text()], status="incomplete", incomplete_details={"reason": "unknown"})]
        for supplied in fixtures:
            with self.subTest(supplied=supplied), self.assertRaises((ValueError, TypeError)):
                responses_api.completion(supplied)


if __name__ == "__main__":
    unittest.main()
