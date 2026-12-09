#!/usr/bin/env python3
"""Prints every object in the pw-dump output on stdin as one JSON array: verify.sh's `pw_objects`.

pw-dump 1.0.5 prints one JSON array, but when objects go away while it reads, it also prints each
removal, `[{"id": N, "info": null}]`, as an array of its own, before or after the full one. Every
array counts, so a node in any of them is seen. Unless the arrays hold PipeWire's core, it prints
nothing and exits 1: on an empty, cut or removals-only output, and on anything but JSON arrays of
objects. Every guard that reads `pw_objects` then fails closed.
"""
import json
import re
import sys

SPACE = re.compile(r"\s*")


def objects(text):
    """Every object of every JSON array in `text`, in order. Raises ValueError without PipeWire's core."""
    dec, objs = json.JSONDecoder(), []
    i = SPACE.match(text).end()
    while i < len(text):
        doc, i = dec.raw_decode(text, i)
        if not isinstance(doc, list) or not all(isinstance(o, dict) for o in doc):
            raise ValueError("pw-dump prints arrays of objects")
        objs += doc
        i = SPACE.match(text, i).end()
    if not any(o.get("type") == "PipeWire:Interface:Core" for o in objs):
        raise ValueError("no PipeWire core in pw-dump's output")
    return objs


if __name__ == "__main__":
    try:
        objs = objects(sys.stdin.read())
    except ValueError as e:  # JSONDecodeError and UnicodeDecodeError are ValueErrors
        sys.exit(f"pwdump.py: {e}")
    json.dump(objs, sys.stdout)
