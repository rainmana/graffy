"""TinyBrain beta.7 and beta.8 read shapes for the stdio fixture."""
import base64
import hashlib
import sys

SCOPE = "05ed3fa0-bed8-44a5-b2de-1bc7cd204733"
NOTES = ["cobalt", "cedar", "marble"]


def tools(searched):
    return [{
        "name": name,
        "inputSchema": {"type": "object"},
        "annotations": {
            "readOnlyHint": "--unannotated" not in sys.argv,
            "destructiveHint": searched and "--changed" in sys.argv,
        },
    } for name in ("list_observations", "search_observations", "read_artifacts")]


def original(key):
    data = f"{key} café closed Thursday\r\n".encode()
    if "--binary" in sys.argv:
        data = b"\xff"
    if "--huge" in sys.argv:
        data = b"x" * 6000
    return {
        "observation_id": key,
        "source": "Lab log",
        "ingested_unix_ms": 42,
        "engagement_id": SCOPE,
        "bytes": len(data),
        "sha256": hashlib.sha256(data).hexdigest(),
        "content_base64": base64.b64encode(data).decode(),
    }


def lookup(name, args):
    if name == "list_observations":
        assert args == {"limit": 1, "sha256": "0" * 64}
        return {"engagement_id": SCOPE, "observations": [], "next_after": None}
    if name == "search_observations":
        assert set(args) == {"query", "limit"} and args["limit"] == 3
        hits = [{"key": k, "source": "Lab log", "ingested_unix_ms": "42"} for k in NOTES]
        if "--duplicate" in sys.argv:
            hits[1] = hits[0]
        return {"hits": [] if "--no-hits" in sys.argv else hits}
    assert name == "read_artifacts" and args == {"ids": NOTES}
    rows = [original(k) for k in NOTES]
    for option, field, value in [
        ("--corrupt", "sha256", "0" * 64),
        ("--bad-size", "bytes", 0),
        ("--bad-base64", "content_base64", "***"),
        ("--swapped", "observation_id", "cobalt"),
        ("--foreign", "engagement_id", "other"),
        ("--source", "source", "Other log"),
        ("--time", "ingested_unix_ms", 43),
    ]:
        if option in sys.argv:
            rows[-1][field] = value
    if "--partial" in sys.argv:
        rows.pop()
    return {"engagement_id": "other" if "--wrong-batch" in sys.argv else SCOPE,
            "observations": rows}
