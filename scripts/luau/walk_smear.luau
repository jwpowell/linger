-- Walking smear probe: the player walks forward for 2 s with real input (player.input), stops, and
-- the frame is compared with a supersampled reference of the same stopping pose as it settles.
-- The walk is done twice from the same start: the first finds the stopping pose and builds the
-- reference there, the second is measured. Returns numbers only (CIEDE2000, delta_e kernel).
--   lingerctl script scripts/luau/walk_smear.luau --wait
local args = ARGS or {}
call("env.time", {hour = args.hour or 10.0, settle = true})
call("env.weather", {wind_speed = 0.0})
local start = call("camera.get", {})
local function de(label)
  local d = call("probe.run", {name = "delta_e"})
  return {label = label, mean = d.mean, p95 = d.p95, over_2 = d.fraction_over_2}
end
local function go_start()
  _call("camera.set", {pos = start.pos, yaw_deg = args.yaw or 30.0, pitch_deg = args.pitch or -20.0})
  wait_frames(2)
  call("player.input", {keys = {}})
  wait_frames(240)
end
local function walk()
  call("player.input", {keys = {"forward"}})
  wait_frames(args.frames or 120)
  call("player.input", {keys = {}})
end

go_start()
walk()
wait_frames(60)
local stop = call("camera.get", {})
call("reference.build", {frames = 256})
wait_frames(240)
local out = {still = de("still"), settle = {}, stop = stop.pos}

go_start()
walk()
for _, w in ipairs({{"0 s", 0}, {"0.25 s", 15}, {"1 s", 45}, {"3 s", 120}, {"6 s", 180}}) do
  wait_frames(w[2])
  table.insert(out.settle, de(w[1]))
end
out.stop2 = call("camera.get", {}).pos
return out
