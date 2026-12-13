-- G1 windowed check: the dig scenario by its key, two spadefuls by the F key, then walk across
-- the hole and the heap and read the eye height over the ground on the way (footing on dug ground).
call("hud.key", {key = "Digit7"})
wait_frames(120)
local function bite()
  call("hud.key", {key = "KeyF"})
  local s = call("ground.state", {})
  while s.busy do wait_frames(10); s = call("ground.state", {}) end
end
local cam0 = call("camera.get", {})
bite()                       -- dig
call("hud.key", {key = "KeyF"}) -- throw back into the hole's edge (same view)
wait_frames(200)
bite()
local dig = call("ground.state", {})
-- Walk forward 3 s across where the hole is.
local trace = {}
call("player.input", {keys = {"forward"}})
for i = 1, 18 do
  wait_frames(10)
  local c = call("camera.get", {})
  local g = call("ground.state", {pos = {c.pos[1], c.pos[3]}})
  table.insert(trace, {x = c.pos[1], z = c.pos[3], eye_over_ground = c.pos[2] - g.surface_m, ground_m = g.surface_m})
end
call("player.input", {keys = {}})
return {start = cam0.pos, dig = dig.pos, depth_cm = (dig.generated_m - dig.surface_m) * 100, trace = trace,
  timings = call("timings", {frames = 600})}
