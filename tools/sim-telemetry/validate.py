#!/usr/bin/env python3
# 107T Fleet Link: new file, not part of the original Hardpoint.
# Licensed under the Apache License, Version 2.0 (see LICENSE at the repository root).
"""Check recordings against schema/sc_game_telemetry_v1.proto.

Every field name must exist on its message, enums must be valid names, numbers must be numbers,
64-bit integers strings, and `t` must rise. Works on generated and real recordings alike.

    python3 tools/sim-telemetry/validate.py tools/sim-telemetry/recordings/*.jsonl
"""

import json
import re
import sys
from pathlib import Path

SCHEMA = Path(__file__).resolve().parents[2] / "schema" / "sc_game_telemetry_v1.proto"
SCALARS = {
    "float": "num", "double": "num", "int32": "int", "uint32": "int", "bool": "bool",
    "int64": "str64", "uint64": "str64", "string": "str",
}


def parse_schema(text):
    """Return (messages, enums): messages[name] = {field: (type, repeated)}, enums[name] = {values}."""
    text = re.sub(r"//[^\n]*", "", text)
    messages, enums = {}, {}

    def walk(body, scope):
        pos = 0
        while True:
            m = re.compile(r"\b(message|enum)\s+(\w+)\s*\{").search(body, pos)
            if not m:
                break
            depth, i = 1, m.end()
            while depth:
                depth += {"{": 1, "}": -1}.get(body[i], 0)
                i += 1
            inner = body[m.end():i - 1]
            name = m.group(2)
            if m.group(1) == "enum":
                enums[name] = set(re.findall(r"\b([A-Z][A-Z0-9_]+)\s*=", inner))
            else:
                walk(inner, name)
                flat = re.sub(r"\b(message|enum)\s+\w+\s*\{(?:[^{}]|\{[^{}]*\})*\}", "", inner)
                fields = {}
                for rep, typ, fname in re.findall(r"(repeated\s+|optional\s+)?([\w.]+)\s+(\w+)\s*=\s*\d+\s*;", flat):
                    fields[fname] = (typ, rep.strip() == "repeated")
                messages[name] = fields
            pos = i

    walk(text, None)
    return messages, enums


def check(value, typ, path, messages, enums, errors):
    if typ in SCALARS:
        kind = SCALARS[typ]
        ok = {
            "num": isinstance(value, (int, float)) and not isinstance(value, bool),
            "int": isinstance(value, int) and not isinstance(value, bool),
            "bool": isinstance(value, bool),
            "str64": isinstance(value, str) and re.fullmatch(r"-?\d+", value) is not None,
            "str": isinstance(value, str),
        }[kind]
        if not ok:
            errors.append(f"{path}: expected {typ}, got {value!r}")
    elif typ in enums:
        if value not in enums[typ]:
            errors.append(f"{path}: {value!r} is not a {typ}")
    elif typ in messages:
        if not isinstance(value, dict):
            errors.append(f"{path}: expected {typ} object")
            return
        for k, v in value.items():
            if k not in messages[typ]:
                errors.append(f"{path}.{k}: no such field on {typ}")
                continue
            ftyp, repeated = messages[typ][k]
            if repeated:
                if not isinstance(v, list):
                    errors.append(f"{path}.{k}: expected a list")
                    continue
                for i, item in enumerate(v):
                    check(item, ftyp, f"{path}.{k}[{i}]", messages, enums, errors)
            else:
                check(v, ftyp, f"{path}.{k}", messages, enums, errors)
    else:
        errors.append(f"{path}: unknown type {typ}")


def main(paths):
    messages, enums = parse_schema(SCHEMA.read_text())
    bad = 0
    for p in paths:
        errors, last_t, n = [], -1, 0
        for lineno, line in enumerate(Path(p).read_text().splitlines(), 1):
            if not line.strip():
                continue
            n += 1
            rec = json.loads(line)
            if rec.get("t", -1) < last_t:
                errors.append(f"line {lineno}: t goes backwards")
            last_t = rec.get("t", last_t)
            check(rec.get("frame"), "TelemetryStreamResponse", f"line {lineno}", messages, enums, errors)
        status = "ok" if not errors else f"{len(errors)} problem(s)"
        print(f"{p}: {n} frames, {status}")
        for e in errors[:10]:
            print("   ", e)
        bad += bool(errors)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
