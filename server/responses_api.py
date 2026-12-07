"""Pure, stateless OpenAI Responses / Chat Completions wire-format adapter.

No credentials, I/O, persistence, or provider SDK. The caller validates and caps
the incoming body and performs HTTP transport. Rust remains the final authority
for exact grounded tool arguments; argument JSON strings are never rewritten.
"""
from copy import deepcopy
import json
import math


_MISSING = object()
_BOUNDARY_FIELDS = {
    "model", "messages", "input", "tools", "tool_choice", "functions", "function_call",
    "store", "stream", "include", "previous_response_id", "conversation", "background",
    "max_tokens", "max_completion_tokens", "max_output_tokens",
}


def _string(value, label):
    if not isinstance(value, str) or not value:
        raise ValueError("Invalid " + label)
    return value


def _same_json(left, right):
    # Avoid Python's True == 1 when proving singleton child constraints.
    return json.dumps(left, sort_keys=True, allow_nan=False) == json.dumps(right, sort_keys=True, allow_nan=False)


def _enum_value(schema):
    if isinstance(schema, dict) and isinstance(schema.get("enum"), list) and len(schema["enum"]) == 1:
        return schema["enum"][0]
    return _MISSING


def _rust_fixed_schema(value):
    """The native exact_value_schema shape, used only to recognize safe rewrites."""
    if isinstance(value, dict):
        return {"type": "object", "properties": {key: _rust_fixed_schema(child) for key, child in value.items()},
                "required": list(value), "additionalProperties": False, "enum": [value]}
    if isinstance(value, list):
        return {"type": "array", "items": {"anyOf": [_rust_fixed_schema(child) for child in value]}, "enum": [value]}
    kind = ("null" if value is None else "boolean" if isinstance(value, bool) else
            "string" if isinstance(value, str) else "integer" if isinstance(value, int) else "number")
    return {"type": kind, "enum": [value]}


def _schema(value):
    """Remove only proven redundant composite enums, preserving generic schemas.

    Rust's closed, fully required objects with singleton children need no object
    enum. Its fixed arrays use positional JSON Schema constraints: length and
    order must survive even for mixed 300/318 values. Unrecognized composite
    enums remain intact rather than silently widening their accepted values.
    """
    if isinstance(value, bool):
        return value
    if not isinstance(value, dict):
        raise ValueError("Invalid function schema")
    result = deepcopy(value)
    fixed = _enum_value(value)
    if value.get("type") == "object" and isinstance(fixed, dict):
        properties = value.get("properties")
        required = value.get("required")
        if (isinstance(properties, dict) and set(properties) == set(fixed)
                and isinstance(required, list) and all(isinstance(key, str) for key in required)
                and set(required) == set(properties) and value.get("additionalProperties") is False
                and all(_enum_value(child) is not _MISSING
                        and _same_json(_enum_value(child), fixed[key]) for key, child in properties.items())):
            result.pop("enum")
    elif value.get("type") == "array" and isinstance(fixed, list):
        items = value.get("items")
        # Recognize the exact Rust generator, not arbitrary schemas whose other
        # constraints could give `items` a different meaning.
        if (set(value) <= {"type", "items", "enum", "title", "description", "$comment"}
                and isinstance(items, dict) and set(items) == {"anyOf"}
                and isinstance(items["anyOf"], list) and len(items["anyOf"]) == len(fixed)
                and all(_same_json(child, _rust_fixed_schema(item))
                        for child, item in zip(items["anyOf"], fixed))):
            result.pop("enum")
            result.pop("items")
            result["prefixItems"] = deepcopy(items["anyOf"])
            result["minItems"] = result["maxItems"] = len(fixed)

    # Only descend into schema-bearing keywords, never examples/default values
    # or a user's property named "enum".
    for key in ("properties", "patternProperties", "$defs", "definitions", "dependentSchemas"):
        if isinstance(result.get(key), dict):
            result[key] = {name: _schema(child) for name, child in result[key].items()}
    for key in ("allOf", "anyOf", "oneOf", "prefixItems"):
        if isinstance(result.get(key), list):
            result[key] = [_schema(child) for child in result[key]]
    for key in ("items", "additionalProperties", "unevaluatedProperties", "contains", "propertyNames",
                "not", "if", "then", "else"):
        if isinstance(result.get(key), (dict, bool)):
            result[key] = _schema(result[key])
        elif key == "items" and isinstance(result.get(key), list):
            result[key] = [_schema(child) for child in result[key]]
    return result


def reasoning_items(value):
    """Validate and copy only standard opaque OpenAI reasoning records.

    The gateway uses this same sanitizer when preserving assistant metadata.
    Raw reasoning content and unrecognized fields never cross the boundary.
    Body size and chat/tool-count limits are enforced by the caller.
    """
    if not isinstance(value, list):
        raise ValueError("Invalid encrypted reasoning items")
    result = []
    for item in value:
        if not isinstance(item, dict) or item.get("type") != "reasoning":
            raise ValueError("Invalid encrypted reasoning item")
        safe = {"type": "reasoning", "id": _string(item.get("id"), "reasoning ID"),
                "summary": [], "encrypted_content": _string(item.get("encrypted_content"), "encrypted reasoning")}
        summary = item.get("summary")
        if not isinstance(summary, list):
            raise ValueError("Invalid reasoning summary")
        for part in summary:
            if (not isinstance(part, dict) or part.get("type") != "summary_text"
                    or not isinstance(part.get("text"), str)):
                raise ValueError("Invalid reasoning summary")
            safe["summary"].append({"type": "summary_text", "text": part["text"]})
        if item.get("status") is not None:
            if item["status"] != "completed":
                raise ValueError("Unfinished encrypted reasoning item")
            safe["status"] = "completed"
        result.append(safe)
    return result


def _arguments(value):
    if not isinstance(value, str):
        raise ValueError("Invalid function arguments")

    def reject_constant(_):
        raise ValueError("Invalid function argument JSON")

    def finite_float(text):
        number = float(text)
        if not math.isfinite(number):
            raise ValueError("Invalid function argument number")
        return number

    def unique_object(pairs):
        result = {}
        for key, item in pairs:
            if key in result:
                raise ValueError("Duplicate function argument key")
            result[key] = item
        return result

    if not isinstance(json.loads(value, parse_constant=reject_constant, parse_float=finite_float,
                                 object_pairs_hook=unique_object), dict):
        raise ValueError("Function arguments must be a JSON object")
    return value


def request_payload(canonical, model, extra_body, output_cap):
    """Convert validated text-only Chat history into a bounded Responses body."""
    if type(output_cap) is not int or output_cap < 16:
        raise ValueError("Responses output cap must be at least 16 held tokens")
    if not isinstance(canonical, dict) or not isinstance(extra_body, dict):
        raise ValueError("Invalid Responses request")
    messages = canonical.get("messages")
    if not isinstance(messages, list) or not messages:
        raise ValueError("Invalid messages")
    result = {key: deepcopy(value) for key, value in extra_body.items() if key not in _BOUNDARY_FIELDS}
    result.update({"model": _string(model, "model"), "store": False, "stream": False,
                   "max_output_tokens": output_cap, "include": ["reasoning.encrypted_content"], "input": []})
    for message in messages:
        if not isinstance(message, dict):
            raise ValueError("Invalid message")
        role, content = message.get("role"), message.get("content")
        if role not in {"system", "developer", "user", "assistant", "tool"}:
            raise ValueError("Invalid message role")
        if not isinstance(content, str) and not (role == "assistant" and content is None):
            raise ValueError("Only text messages are supported")
        if role == "tool":
            result["input"].append({"type": "function_call_output",
                                    "call_id": _string(message.get("tool_call_id"), "tool call ID"),
                                    "output": content})
            continue
        if role == "assistant":
            if "alfe_reasoning_items" in message:
                result["input"].extend(reasoning_items(message["alfe_reasoning_items"]))
            if content:
                result["input"].append({"role": role, "content": content})
            calls = message.get("tool_calls") or []
            if not isinstance(calls, list):
                raise ValueError("Invalid tool calls")
            for call in calls:
                if not isinstance(call, dict) or call.get("type") != "function" or not isinstance(call.get("function"), dict):
                    raise ValueError("Invalid tool call")
                result["input"].append({"type": "function_call", "call_id": _string(call.get("id"), "tool call ID"),
                                        "name": _string(call["function"].get("name"), "function name"),
                                        "arguments": _arguments(call["function"].get("arguments"))})
            if not content and not calls:
                raise ValueError("Assistant requires text or a tool call")
        else:
            result["input"].append({"role": role, "content": content})
    if "tools" in canonical:
        if not isinstance(canonical["tools"], list):
            raise ValueError("Invalid tools")
        result["tools"] = []
        for tool in canonical["tools"]:
            if not isinstance(tool, dict) or tool.get("type") != "function" or not isinstance(tool.get("function"), dict):
                raise ValueError("Invalid function tool")
            function = tool["function"]
            safe = {"type": "function", "name": _string(function.get("name"), "function name"),
                    "parameters": _schema(function.get("parameters")), "strict": False}
            if isinstance(function.get("description"), str):
                safe["description"] = function["description"]
            result["tools"].append(safe)
    if "tool_choice" in canonical:
        choice = canonical["tool_choice"]
        if isinstance(choice, str) and choice in {"auto", "none", "required"}:
            result["tool_choice"] = choice
        elif isinstance(choice, dict) and choice.get("type") == "function" and isinstance(choice.get("function"), dict):
            result["tool_choice"] = {"type": "function", "name": _string(choice["function"].get("name"), "tool choice")}
        else:
            raise ValueError("Invalid tool choice")
    return result


def completion(payload):
    """Convert a complete non-streamed Responses document to the gateway shape.

    Incomplete/refused responses never expose actionable calls. Actual API token
    counters include reasoning tokens; they must not be inferred from text.
    """
    if not isinstance(payload, dict) or not isinstance(payload.get("output"), list):
        raise ValueError("Invalid Responses output")
    status = payload.get("status")
    if status not in {"completed", "incomplete"} or payload.get("error") is not None:
        raise ValueError("Unsuccessful Responses output")
    finish = "stop"
    if status == "incomplete":
        details = payload.get("incomplete_details")
        reason = details.get("reason") if isinstance(details, dict) else None
        if reason not in {"max_output_tokens", "content_filter"}:
            raise ValueError("Invalid incomplete response reason")
        finish = "length" if reason == "max_output_tokens" else "content_filter"
    text, calls, encrypted = [], [], []
    seen_calls = set()
    for item in payload["output"]:
        if not isinstance(item, dict):
            raise ValueError("Invalid Responses item")
        kind = item.get("type")
        if kind == "reasoning":
            if item.get("status") in {"incomplete", "in_progress"}:
                if finish == "stop":
                    finish = "length"
            elif item.get("encrypted_content") is not None:
                encrypted.extend(reasoning_items([item]))
        elif kind == "message":
            if item.get("role") != "assistant" or not isinstance(item.get("content"), list):
                raise ValueError("Invalid assistant output")
            if item.get("status") not in {None, "completed", "incomplete", "in_progress"}:
                raise ValueError("Invalid assistant output status")
            if item.get("status") in {"incomplete", "in_progress"} and finish == "stop":
                finish = "length"
            for part in item["content"]:
                if not isinstance(part, dict):
                    raise ValueError("Invalid output content")
                if part.get("type") == "output_text" and isinstance(part.get("text"), str):
                    text.append(part["text"])
                elif part.get("type") == "refusal" and isinstance(part.get("refusal"), str):
                    text.append(part["refusal"])
                    finish = "content_filter"
                else:
                    raise ValueError("Invalid output content")
        elif kind == "function_call":
            call_id = _string(item.get("call_id"), "tool call ID")
            if call_id in seen_calls:
                raise ValueError("Duplicate tool call ID")
            seen_calls.add(call_id)
            if item.get("status") not in {None, "completed", "incomplete", "in_progress"}:
                raise ValueError("Invalid function call status")
            if item.get("status") in {"incomplete", "in_progress"} and finish == "stop":
                finish = "length"
            calls.append(item)
        else:
            raise ValueError("Unsupported Responses output item")
    message = {"role": "assistant", "content": "".join(text) or None}
    if finish == "stop" and calls:
        message["tool_calls"] = [{"type": "function", "id": item["call_id"], "function": {
            "name": _string(item.get("name"), "function name"), "arguments": _arguments(item.get("arguments"))}}
            for item in calls]
        finish = "tool_calls"
    elif finish in {"length", "content_filter"}:
        message["content"] = message["content"] or (
            "The response was incomplete. Please try again." if finish == "length"
            else "The provider declined this response.")
    if not message["content"] and not message.get("tool_calls"):
        raise ValueError("Empty Responses output")
    if encrypted and finish in {"stop", "tool_calls"}:
        message["alfe_reasoning_items"] = encrypted
    usage = payload.get("usage")
    if not isinstance(usage, dict) or any(type(usage.get(key)) is not int or not 0 <= usage[key] <= 2**31 - 1
                                          for key in ("input_tokens", "output_tokens")):
        raise ValueError("Invalid Responses token usage")
    prompt, output = usage["input_tokens"], usage["output_tokens"]
    return {"choices": [{"index": 0, "message": message, "finish_reason": finish}],
            "usage": {"prompt_tokens": prompt, "completion_tokens": output, "total_tokens": prompt + output}}
