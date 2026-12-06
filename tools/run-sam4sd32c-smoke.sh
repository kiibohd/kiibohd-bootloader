#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"
board="$root/boards/sam4sd32c-smoke"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
target_dir="$board/target"

cargo build --manifest-path "$board/Cargo.toml" --target-dir "$target_dir" \
    --target thumbv7em-none-eabi --release --locked

elf="$target_dir/thumbv7em-none-eabi/release/sam4sd32c-smoke"
symbols="$scratch/symbols"
arm-none-eabi-nm "$elf" > "$symbols"

symbol() {
    awk -v key="$1" '$3 == key { print "0x" $1; found = 1; exit } END { if (!found) exit 1 }' "$symbols"
}

base=$(symbol __vector_table)
stack=$(symbol _stack_start)
reset=$(symbol Reset)
result=$(symbol SMOKE_RESULT)
test "$((base))" -eq "$((0x20000000))"
test "$((stack))" -eq "$((0x20028000))"
test "$((result))" -ge "$((0x20010000))"
test "$((result))" -lt "$((stack))"

arm-none-eabi-objcopy -O binary "$elf" "$scratch/smoke.bin"
size=$(wc -c < "$scratch/smoke.bin")
test "$size" -le 16384
test "$((reset))" -ge "$((base))"
test "$((reset))" -lt "$((base + size))"
entry=$(printf '0x%08x' "$((reset | 1))")

cat > "$scratch/smoke.jlink" <<SCRIPT
r
h
loadbin $scratch/smoke.bin, $base
w4 $result, 0
wreg MSP, $stack
SetPC $entry
g
sleep 30000
h
mem32 $result, 1
r
exit
SCRIPT

JLinkExe -Device ATSAM4SD32C -If SWD -Speed 1000 -AutoConnect 1 -NoGui 1 \
    -CommanderScript "$scratch/smoke.jlink" > "$scratch/jlink.log" 2>&1 || {
    cat "$scratch/jlink.log"
    exit 1
}
cat "$scratch/jlink.log"
grep -iq "^${result#0x} = 4b424c01" "$scratch/jlink.log"
