#!/usr/bin/env python3
"""Check cold playback and seeking without changing the computer's network.

With no --track, only a generated WAV is tested. To test subscriber playback,
first prepare the track in a dedicated provider profile, then quit the app and
its helper. Set CORTLAND_APPLE_RUNTIME_HELPER, CORTLAND_APPLE_RUNTIME_DIR and
CORTLAND_APPLE_PROFILE_DIR as for the desktop app. No credentials are printed.
"""

import argparse
import itertools
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import tempfile
import time
import wave


def isolate():
    # Descendants, including a freshly started native helper, inherit isolation.
    if sys.platform == "darwin":
        return ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)"]
    if sys.platform == "linux":
        return ["unshare", "--user", "--map-root-user", "--net", "--"]
    raise SystemExit("Network isolation requires macOS sandbox-exec or Linux unshare")


def verify(command, track, quality):
    sequence = itertools.count(1)
    expected = {"stereo", "aac"} if quality == "stereo" else {quality}
    env = {key: value for key, value in os.environ.items() if not key.startswith("CORTLAND_")}
    if "CORTLAND_APPLE_STOREFRONT" in os.environ:
        env["CORTLAND_APPLE_STOREFRONT"] = os.environ["CORTLAND_APPLE_STOREFRONT"]
    with subprocess.Popen(
        isolate() + command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, start_new_session=True, text=True, env=env,
    ) as player:
        def request(method, **params):
            number = next(sequence)
            player.stdin.write(json.dumps(dict(id=number, method=method, params=params)) + "\n")
            player.stdin.flush()
            if not select.select([player.stdout], [], [], 10)[0]:
                raise SystemExit("Player timed out")
            line = player.stdout.readline()
            if not line:
                raise SystemExit("Player or network isolation failed to start")
            reply = json.loads(line)
            if reply["id"] != number or not reply["ok"]:
                raise SystemExit(f"Offline {method} request failed")
            state = reply["result"]
            if state["volume"] != 0:
                raise SystemExit("Player did not remain muted")
            return state

        def check_progress(start):
            first = None
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline:
                state = request("state")
                if state["status"] == "playing" and state["trackId"] == track:
                    position = state["position"]
                    if quality and (state["quality"] or {}).get("mode") not in expected:
                        raise SystemExit("Unexpected active audio format")
                    if first is None:
                        if not start <= position < start + 3000:
                            raise SystemExit("Unexpected initial playback position")
                        first = position
                    elif position >= first + 1000:
                        return
                time.sleep(0.1)
            raise SystemExit("Playback did not advance while offline")

        try:
            request("volume", percent=0)
            request("play", trackId=track, quality=quality or "stereo")
            check_progress(0)
            request("seek", position=65000)
            check_progress(65000)
            request("stop")
            player.stdin.close()
            if player.wait(timeout=5):
                raise SystemExit("Player failed to shut down")
        finally:
            if player.poll() is None:
                os.killpg(player.pid, signal.SIGKILL)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("audio", type=Path, help="Built cortland-audio executable")
    parser.add_argument("--track", help="Downloaded catalog song ID, at least 70 seconds long")
    parser.add_argument("--quality", choices=["stereo", "lossless", "hires", "atmos"],
                        help="Required subscriber format (default lossless)")
    args = parser.parse_args()
    if args.quality and not args.track:
        parser.error("--quality requires --track")
    if args.track is not None and not (args.track.isascii() and args.track.isdigit()):
        parser.error("--track requires a numeric catalog ID")
    paths = ["CORTLAND_APPLE_" + key for key in ("RUNTIME_HELPER", "RUNTIME_DIR", "PROFILE_DIR")]
    if args.track and not all(os.environ.get(name) for name in paths):
        parser.error("Set the three runtime paths described in --help")

    # A positive control distinguishes a missing offline path from a sandbox
    # that cannot launch the binary or open the default audio device.
    with tempfile.TemporaryDirectory(prefix="cortland-offline-") as folder:
        root = Path(folder)
        with wave.open(str(root / "control.wav"), "wb") as wav:
            wav.setparams((2, 2, 44100, 0, "NONE", ""))
            for _ in range(70):
                wav.writeframesraw(bytes(44100 * 4))
        manifest = root / "media.json"
        manifest.write_text(json.dumps({"control": {"stereo": "control.wav"}}))
        verify([args.audio, "serve", manifest], "control", None)
        print("Local WAV control passed with networking blocked", flush=True)

    if args.track:
        verify([args.audio, "stream", *(os.environ[name] for name in paths)],
               args.track, args.quality or "lossless")
        print("Subscriber playback and seek passed with networking blocked")


if __name__ == "__main__":
    try:
        main()
    except (OSError, subprocess.TimeoutExpired, ValueError, KeyError):
        raise SystemExit("Playback check failed. Check isolation, the executable and runtime paths.") from None
