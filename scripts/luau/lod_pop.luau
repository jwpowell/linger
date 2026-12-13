-- Detail-level pop probe (R3, B11): the player walks with real input (player.input) and every
-- frame the pop kernel measures the 99.9th percentile of 8x8 block brightness change after reprojection. A tile
-- that switches level in one frame shows as a spike over the walk's steady level. Numbers only.
--   lingerctl script.run path=scripts/luau/lod_pop.luau wait=true
local args = ARGS or {}
call("env.time", {hour = args.hour or 16.5, settle = true})
call("env.weather", {wind_speed = 0.0})
local start = call("camera.get", {})
_call("camera.set", {pos = args.pos or start.pos, yaw_deg = args.yaw or 200.0, pitch_deg = args.pitch or -15.0})
wait_frames(2)
call("player.input", {keys = {}})
wait_frames(args.settle or 600)
call("player.input", {keys = {"forward"}})
-- Over the whole walk: the tail of the block-change histogram. Pops sit in p999 and max.
local r = call("probe.run", {name = "pop", frames = args.frames or 480})
call("player.input", {keys = {}})
return {blocks = r.blocks, p50 = r.p50, p99 = r.p99, p999 = r.p999, max = r.max}
