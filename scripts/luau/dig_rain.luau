-- G2 dig-and-rain test: dig a hole in the pavement at the spawn point, then a thunderstorm
-- (60 mm/h by default) for `storm_s` seconds and a dry spell after. Reports the water standing in
-- the hole and on the flat ground beside it once a game-minute, and the frame cost. Numbers only.
local args = ARGS or {}
call("env.time", {hour = args.hour or 14.0, settle = true})
local start = call("camera.get", {})
local yaw, pitch = 200.0, -60.0
_call("camera.set", {pos = start.pos, yaw_deg = yaw, pitch_deg = pitch})
wait_frames(60)
local function finish()
  local s = call("ground.state", {})
  while s.busy do wait_frames(10); s = call("ground.state", {}) end
end
for i = 1, args.bites or 3 do
  _call("camera.set", {pos = start.pos, yaw_deg = yaw, pitch_deg = pitch}); wait_frames(2)
  local r = call("spade.use", {}); if r.error then return {error = r.error} end
  finish()
  _call("camera.set", {pos = start.pos, yaw_deg = yaw + 90, pitch_deg = pitch}); wait_frames(2)
  r = call("spade.use", {}); if r.error then return {error = r.error, throw = true} end
  finish()
end
wait_frames(60)
local hole = call("ground.state", {})
local a = math.rad(yaw)
local flat = {hole.pos[1] - math.cos(a) * 1.0, hole.pos[2] - math.sin(a) * 1.0}
call("env.weather", {rain_mm_h = args.rain or 60.0})
local log = {}
local function sample(phase)
  local w = call("water.state", {pos = hole.pos})
  local f = call("water.state", {pos = flat})
  table.insert(log, {phase = phase, hole_mm = w.depth_m * 1000, flat_mm = f.depth_m * 1000, wet = w.wet_cells,
    surface_l = w.surface_m3 * 1000, soaked_l = w.soaked_m3 * 1000, max_mm = w.max_depth_m * 1000})
end
for k = 1, math.floor((args.storm_s or 300) / 60) do wait_seconds(60); sample("storm") end
local shots = {}
local function shot()
  if not args.shots then return end
  local back = {hole.pos[1] - math.sin(a) * 1.3, hole.pos[2] + math.cos(a) * 1.3}
  local gs = call("ground.state", {pos = back})
  _call("camera.set", {pos = {back[1], gs.surface_m + 1.62, back[2]}, yaw_deg = yaw, pitch_deg = -40})
  wait_frames(180)
  table.insert(shots, call("frame", {width = 1200, height = 675}).path)
end
shot()
call("env.weather", {rain_mm_h = 0.0})
for k = 1, math.floor((args.dry_s or 180) / 60) do wait_seconds(60); sample("after") end
shot()
return {shots = shots, hole_depth_cm = (hole.generated_m - hole.surface_m) * 100, layers = hole.layers_here, log = log,
  timings = call("timings", {frames = 600})}
