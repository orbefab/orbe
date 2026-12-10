"""The manifest and diagnostic checks the ESP32-S3 example scripts share."""

import argparse
import json
import sys
from pathlib import Path


def check_manifest(manifest: dict, netlist: dict) -> None:
    part = next(part for part in netlist["parts"] if part["kind"] == "esp32s3")
    want = [{"role": "rom", **part["rom"]}]
    want += [
        {"role": "flash", "sha256": region["sha256"], "bytes": region["bytes"], "offset": region["offset"]}
        for region in part["firmware"]["flash"]
    ]
    if manifest["blobs"] != want:
        raise ValueError(f"manifest.json lists {manifest['blobs']}, not {want}")


def check_diagnostics(diagnostics: list[dict]) -> None:
    errors = [item["code"] for item in diagnostics if item["severity"] == "error"]
    if errors:
        raise ValueError(f"the run holds errors {errors}")


def run_check(label: str, check, description: str, exceptions: tuple[type[BaseException], ...] | None = None) -> int:
    """`--check RUN_DIR`. A failure prints `label` and the error, including bad JSON."""
    if exceptions is None:
        exceptions = (ValueError, OSError, KeyError, json.JSONDecodeError)
    parser = argparse.ArgumentParser(description=description, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", type=Path, metavar="RUN_DIR", required=True)
    args = parser.parse_args()
    try:
        check(args.check)
    except exceptions as error:
        print(f"{label}: {error}", file=sys.stderr)
        return 1
    return 0
