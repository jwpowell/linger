# bench.sh MODEL [llamacpp-args]: load, run the hard tests, print one block of results, unload.
m=$1; args=${2:-}
echo "######## $m  args='$args'"
if [ -n "$args" ]; then lemonade load $m --ctx-size 16384 --llamacpp vulkan --llamacpp-args "$args" 2>&1 | tail -1
else lemonade load $m --ctx-size 16384 --llamacpp vulkan 2>&1 | tail -1; fi
rocm-smi --showmeminfo vram | grep -o 'Used Memory (B): [0-9]*' | head -1
python3 judge.py $m fast hard | tail -1
python3 ladder.py $m | tail -1
python3 lines.py $m fast 2>/dev/null | awk '{t=($0 ~ /"straight": *true/)} NR<=4{h+=t} NR>4{f+=t} END{print "  straight lines: found " h "/4 faulty (3 crosses + biome bands), false alarms " f "/10 clean"}'
python3 clip.py $m | tail -1
python3 pairs.py $m | tail -1
lemonade unload 2>&1 | tail -1
