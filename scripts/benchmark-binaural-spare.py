#!/usr/bin/env python3
"""Compare macOS app-process usage with and without a spare binaural renderer."""

import argparse
import itertools
import json
import os
import statistics
import subprocess
import sys
import time


def process_usage(pid):
    cpu_time, rss_kib = subprocess.check_output(
        ["ps", "-p", str(pid), "-o", "time=,rss="], text=True
    ).split()
    cpu_seconds = 0.0
    for component in cpu_time.replace("-", ":").split(":"):
        cpu_seconds = cpu_seconds * 60 + float(component)
    return cpu_seconds, int(rss_kib) / 1024


def measure(args, enabled, skip):
    settings = dict(
        os.environ,
        CORTLAND_ATMOS_OUTPUT="binaural",
        CORTLAND_BINAURAL_SPARE="on" if enabled else "off",
    )
    sequence = itertools.count(1)
    command = [args.binary, "stream", args.helper, args.runtime, args.profile]
    with subprocess.Popen(
        command, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=settings
    ) as player:
        def request(method, **params):
            request_id = next(sequence)
            player.stdin.write(
                json.dumps(dict(id=request_id, method=method, params=params)) + "\n"
            )
            player.stdin.flush()
            line = player.stdout.readline()
            if not line:
                raise RuntimeError("Playback exited before replying")
            reply = json.loads(line)
            if reply["id"] != request_id or not reply["ok"]:
                raise RuntimeError(f"{method} failed: {reply.get('error', {})}")
            return reply["result"]

        playing_rss = []

        def wait_for_audio(track, minimum_ms, sample_memory=False):
            deadline = time.monotonic() + 30
            next_sample = 0.0
            while time.monotonic() < deadline:
                state = request("state")
                if state["trackId"] == track and state["status"] == "playing":
                    now = time.monotonic()
                    if sample_memory and now >= next_sample:
                        playing_rss.append(process_usage(player.pid)[1])
                        next_sample = now + 0.1
                    if state["position"] >= minimum_ms:
                        return now
                time.sleep(0.02)
            raise RuntimeError("Audio did not reach the measurement point")

        request("volume", percent=0)
        request("play", trackId=args.track, quality="atmos")
        wait_for_audio(args.track, 3000, sample_memory=True)
        skip_ms = None
        if skip:
            started = time.monotonic()
            request("play", trackId=args.next_track, quality="atmos")
            skip_ms = round((wait_for_audio(args.next_track, 32) - started) * 1000)
            wait_for_audio(args.next_track, 2000)

        request("pause")
        time.sleep(0.2)
        cpu_seconds, rss_mib = process_usage(player.pid)
        request("stop")
        player.stdin.close()
        return dict(
            cpu_seconds=cpu_seconds,
            rss_mib=rss_mib,
            peak_first_track_rss_mib=max(playing_rss),
            skip_ms=skip_ms,
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", help="Built cortland-audio executable")
    parser.add_argument("helper", help="Native helper executable")
    parser.add_argument("runtime", help="Native runtime directory")
    parser.add_argument("profile", help="Authenticated profile directory")
    parser.add_argument("track", help="First Atmos catalog song ID")
    parser.add_argument("next_track", help="Different Atmos catalog song ID")
    parser.add_argument("--trials", type=int, default=3, help="Paired runs per workload")
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("This benchmark requires macOS process accounting")
    if args.trials < 1 or args.track == args.next_track:
        parser.error("Supply a positive trial count and two distinct tracks")

    for skip in (False, True):
        workload = "skip" if skip else "one-track"
        pairs = []
        for trial in range(args.trials):
            pair = {}
            for enabled in ((False, True) if trial % 2 == 0 else (True, False)):
                try:
                    result = measure(args, enabled, skip)
                except RuntimeError as error:
                    print(f"{workload} spare={enabled}: {error}. Retrying once.", file=sys.stderr)
                    result = measure(args, enabled, skip)
                pair[enabled] = result
                print(json.dumps(dict(workload=workload, spare=enabled, **result)), flush=True)
            pairs.append(pair)
        fields = ["cpu_seconds", "rss_mib", "peak_first_track_rss_mib"]
        if skip:
            fields.append("skip_ms")
        delta = {
            field: round(
                statistics.median(pair[True][field] - pair[False][field] for pair in pairs), 3
            )
            for field in fields
        }
        print(json.dumps(dict(workload=workload, paired_median_change=delta)), flush=True)


if __name__ == "__main__":
    main()
