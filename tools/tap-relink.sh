#!/bin/bash
# The audio tap against a PipeWire of its own (no sound, no real devices): the Engine's stream ends and another starts,
# while the default source (the "microphone") carries a tone all the time. Linux, through run-hidden:
#   run-hidden tools/tap-relink.sh
# Needs pipewire, wireplumber, pipewire-pulse, pacat and python3. Takes about 30 s once built.
set -e
cd "$(dirname "$0")/.."
bin=${TAP_TEST_BIN:-$(cargo test -p singularityd --lib --locked --no-run 2>&1 | sed -n 's/.*(\(.*singularityd-[0-9a-f]*\)).*/\1/p')}
dir=$(mktemp -d /tmp/sgl-XXXX)
trap 'kill $(jobs -p) 2>/dev/null; rm -r "$dir"' EXIT
unset PIPEWIRE_REMOTE PULSE_SINK PULSE_SOURCE
export XDG_RUNTIME_DIR=$dir PIPEWIRE_RUNTIME_DIR=$dir PULSE_RUNTIME_PATH=$dir/pulse
pipewire >/dev/null 2>&1 & sleep 1
wireplumber >/dev/null 2>&1 & sleep 1
pipewire-pulse >/dev/null 2>&1 & sleep 2
export PULSE_SERVER=unix:$dir/pulse/native
pactl load-module module-null-sink sink_name=out >/dev/null
pactl load-module module-null-sink sink_name=room >/dev/null
pactl set-default-sink out
pactl load-module module-remap-source master=room.monitor source_name=mic >/dev/null # a source, as a microphone is
pactl set-default-source mic
cp "$(realpath "$(command -v pacat)")" "$dir/soloist" # the tap knows the Engine's stream by its program's name
tone() { python3 -c "
import math,struct,sys
b=b''.join(struct.pack('<2f',*(0.3*math.sin(2*math.pi*$1*i/44100),)*2) for i in range(44100))
try:
    while True: sys.stdout.buffer.write(b)
except BrokenPipeError: pass" 2>/dev/null; }
fmt="--raw --format=float32le --rate=44100 --channels=2"
tone 200 | pacat -p $fmt --client-name=room -d room & sleep 1
export TAP_TEST_DIR=$dir
"$bin" --ignored --exact --nocapture tests::the_tap_follows_the_engines_stream &
test=$!
engine() { tone 3000 > >(exec -a pacat "$dir/soloist" -p $fmt --client-name=Spotify -d out) & }
engine; sleep 7
pkill -x soloist || true
sleep 7
engine
wait $test
