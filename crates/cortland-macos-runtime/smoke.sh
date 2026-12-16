#!/usr/bin/env bash
# Run only with an isolated profile, without using any subscriber session.
set -euo pipefail
helper="$1"
runtime="$2"
work="$(mktemp -d "${TMPDIR:-/tmp}/cortland-smoke.XXXXXX")"
cleanup() {
    if [[ $? != 0 ]]; then
        echo "Runtime check failed during $mode" >&2
        cat "$work/events" >&2
    fi
    rm -rf "$work"
}
mode=setup
trap cleanup EXIT
probe() {
    mode="$1"
    "$helper" "$runtime" wrapper-main "$@" </dev/null >"$work/events" 2>"$work/loader.log"
}
mode=--libc-symbols
"$helper" "$runtime" "$mode" >"$work/events" 2>"$work/loader.log"
for name in open fcntl flock snprintf sysinfo pthread_attr_getschedpolicy; do
    grep -Fxq "$name" "$work/events"
done
probe --sqlite-test "$work/db"
grep -q '"nativeFunctionCorrect":true' "$work/events"
grep -q '"nullBlockCopyCorrect":true' "$work/events"
grep -q '"passed":true' "$work/events"
status=0
probe --sqlite-test "$work/absent/db" || status=$?
[[ $status == 1 ]]
grep -q '"passed":false' "$work/events"
probe --cf-string
grep -q '"coreFoundationStringVerified":true' "$work/events"
probe --cf-timezone
grep -q '"coreFoundationTimeZonesVerified":true' "$work/events"
probe --wrapper-help
mkdir "$work/profile"
probe --context-init "$work/profile"
grep -q '"nativeStorageReady":true' "$work/events"
grep -q '"nativeContextCreated":true' "$work/events"
grep -q '"cachedAccountPresent":false' "$work/events"
for request in --resume-session --license-probe --decrypt-fd; do
    status=0
    probe "$request" "$work/profile" || status=$?
    [[ $status == 1 ]]
    grep -q '"reason":"no_cached_account"' "$work/events"
done
