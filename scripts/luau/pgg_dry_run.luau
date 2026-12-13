-- PG-G dry run in the windowed game, by the keys a playtester presses: the form view (V), each
-- stop by its number key with a short walk, every field tint (B) and the why readout (I) at each,
-- back to the realistic view. Returns the readout at each stop and the frame times over the run.
local f0 = call("ping", {}).frame
local out = {stops = {}}
local function key(k) call("hud.key", {key = k}) end
local function walk(seconds)
  call("player.input", {keys = {"forward"}})
  wait_seconds(seconds)
  call("player.input", {keys = {}})
end

key("KeyV")
wait_seconds(2)
key("KeyI")
for n = 1, 6 do
  key("Digit" .. n)
  wait_seconds(6)
  walk(3)
  local why = call("place.why", {})
  table.insert(out.stops, {stop = n, why = why.why, d50_m = why.d50_m, loose_m = why.loose_m})
end
for _ = 1, 6 do
  key("KeyB")
  wait_seconds(4)
end
key("KeyI")
key("KeyV")
wait_seconds(3)
out.timings = call("timings", {since_frame = f0})
return out
