-- The spade (G1): dig `bites` spadefuls at one spot where the player looks, throwing each to the
-- side, and report the hole's depth, the effort, and the frame cost of each bite. Numbers only.
--   lingerctl script.run path=scripts/luau/dig.luau wait=true
local args = ARGS or {}
call("env.time", {hour = args.hour or 9.5, settle = true})
local start = call("camera.get", {})
local pos = start.pos
if args.at then
  local g = call("ground.state", {pos = args.at})
  pos = {args.at[1], g.surface_m + 1.62, args.at[2]}
end
local yaw, pitch = args.yaw or 200.0, args.pitch or -60.0
_call("camera.set", {pos = pos, yaw_deg = yaw, pitch_deg = pitch})
wait_frames(args.settle or 200)
local function finish()
  local s = call("ground.state", {})
  while s.busy do
    wait_frames(10)
    s = call("ground.state", {})
  end
  return s
end
local out = {}
local here = nil
for i = 1, args.bites or 6 do
  _call("camera.set", {pos = pos, yaw_deg = yaw, pitch_deg = pitch})
  wait_frames(2)
  local t0 = call("ping", {}).tick
  local r = call("spade.use", {})
  if r.error then return {error = r.error, bite = i} end
  local s = finish()
  local dig_s = (s.tick - t0) / 60
  _call("camera.set", {pos = pos, yaw_deg = yaw + 90, pitch_deg = pitch})
  wait_frames(2)
  local t = call("spade.use", {})
  if t.error then return {error = t.error, bite = i, throw = true} end
  finish()
  local g = call("ground.state", {})
  table.insert(out, {bite = i, dig_s = dig_s, litres = s.load and s.load.litres, kg = s.load and s.load.kg,
    what = s.load and s.load.materials, depth_cm = (g.generated_m - g.surface_m) * 100, cells = g.cells_disturbed})
end
-- Let it settle and the tiles catch up, then read the hole at its centre.
wait_frames(120)
_call("camera.set", {pos = pos, yaw_deg = yaw, pitch_deg = pitch})
wait_frames(60)
local shots = {}
if args.shots then
  -- Step back and look at the hole and the spoil (for eyes, at most 1200 px).
  for k, v in ipairs({{back = 1.2, pitch = -45}, {back = 2.5, pitch = -30}}) do
    local a = math.rad(yaw)
    local at = {pos[1] - math.sin(a) * v.back, pos[3] + math.cos(a) * v.back}
    local gs = call("ground.state", {pos = at})
    _call("camera.set", {pos = {at[1], gs.surface_m + 1.62, at[2]}, yaw_deg = yaw, pitch_deg = v.pitch})
    wait_frames(240)
    table.insert(shots, call("frame", {width = 1200, height = 675}).path)
  end
end
local g = call("ground.state", {})
return {shots = shots, bites = out, final_depth_cm = (g.generated_m - g.surface_m) * 100, layers = g.layers_here,
  settled = g.settled, timings = call("timings", {frames = 600})}
