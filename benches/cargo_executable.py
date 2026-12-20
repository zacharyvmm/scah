#!/usr/bin/env python3
"""Read Cargo JSON messages on stdin and print one target's executable path."""

import json
import sys


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: cargo_executable.py <target-name>", file=sys.stderr)
        return 2

    target_name = sys.argv[1]
    executable = None
    for line in sys.stdin:
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if (
            message.get("reason") == "compiler-artifact"
            and message.get("target", {}).get("name") == target_name
            and message.get("executable")
        ):
            executable = message["executable"]

    if not executable:
        print(f"cargo reported no executable for target {target_name}", file=sys.stderr)
        return 1

    print(executable)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
