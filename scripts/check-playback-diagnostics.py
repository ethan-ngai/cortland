#!/usr/bin/env python3
"""Exercise rejection paths only. No Apple account, network or audio output needed."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("desktop", type=Path, help="Cortland desktop executable")
    parser.add_argument("audio", type=Path, help="cortland-audio executable")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cortland-log-test-") as folder:
        root = Path(folder)
        marker = "cortland-private-fixture"
        manifest = root / f"{marker}.json"
        env = {k: v for k, v in os.environ.items() if not k.startswith("CORTLAND_")}
        env.update(
            HOME=folder,
            USERPROFILE=folder,
            APPDATA=folder,
            XDG_CONFIG_HOME=folder,
            CORTLAND_APPLE_DEVELOPER_TOKEN=f"{marker}-developer",
            CORTLAND_APPLE_MUSIC_USER_TOKEN=f"{marker}-subscriber",
            CORTLAND_NATIVE_MEDIA_LIBRARY=str(manifest),
        )

        def invoke(command, data=b""):
            run = subprocess.run(
                command, cwd=root, env=env, input=data,
                capture_output=True, timeout=15, check=False,
            )
            if marker.encode() in run.stdout + run.stderr:
                raise SystemExit("Private fixture data appeared in playback diagnostics")
            return run

        def check(command, expected):
            run = invoke(command)
            if run.returncode != 1 or expected.encode() not in run.stderr:
                raise SystemExit(f"Expected a controlled startup failure containing {expected!r}")

        desktop = [args.desktop.resolve(strict=True)]
        audio = [args.audio.resolve(strict=True), "serve", manifest]
        cases = [
            (None, "Could not read media manifest"),
            ({"42": {"lossless": f"https://example.invalid/{marker}?sig={marker}"}}, "local file paths"),
            ({"42": {marker: True}}, "line 1, column"),
            ({f"{marker} ": {"stereo": "song.m4a"}}, "Invalid catalog track ID"),
            ({marker: {}}, "no media paths"),
        ]
        for data, reason in cases:
            if data is not None:
                manifest.write_text(json.dumps(data), encoding="utf-8")
            check(audio, reason)
            check(desktop, reason)
        env["CORTLAND_NATIVE_QUALITY"] = marker
        check(desktop, "Unknown audio quality")
        del env["CORTLAND_NATIVE_QUALITY"]

        # Drive the actual stdio service. Both tracks fail before opening an
        # output device. A subsequent state read should still work.
        manifest.write_text(json.dumps({"42": {"stereo": f"{marker}.m4a"}}), encoding="utf-8")
        requests = [
            {"id": 1, "method": "play", "params": {"trackId": marker}},
            {"id": 2, "method": "play", "params": {"trackId": "42"}},
            {"id": 3, "method": "state"},
        ]
        result = invoke(audio, b"".join(json.dumps(req).encode() + b"\n" for req in requests))
        replies = [json.loads(line) for line in result.stdout.splitlines()]
        if (
            result.returncode != 0
            or [reply["id"] for reply in replies] != [1, 2, 3]
            or [reply["ok"] for reply in replies] != [False, False, True]
            or replies[2]["result"]["status"] != "idle"
        ):
            raise SystemExit("Unexpected playback service behavior after rejecting missing media")
        print(f"Passed {2 * len(cases) + 1 + len(requests)} playback diagnostic checks")


if __name__ == "__main__":
    main()
