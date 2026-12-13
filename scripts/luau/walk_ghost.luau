-- Walk ghost probe: the stale image the temporal history carries when the player walks and stops.
-- motion_smear.luau moves the camera with camera.set, and every camera.set starts the history
-- afresh, so it never saw the history a real walk builds (PG-G: ghosting on the rocks walking off
-- from the start). Here the player walks with player.input, started and stopped in the tick phase
-- so the walk ends at the same pose E every time (no acceleration: release stops the player).
-- A first walk finds E; a 256-frame reference is built there with the camera still; the walk is
-- repeated and the first frames after it ends are compared with the reference (CIEDE2000).
-- "fresh" is the noise floor: E with the history dropped, after 1, 4 and 12 frames. A walk frame
-- worse than fresh_4 carries stale image. Returns numbers only.
-- Arguments (args table): hour (default 10), ticks (walk length, default 120), yaw, pitch (deg).
--   lingerctl script scripts/luau/walk_ghost.luau --wait
local args = ARGS or {}
call("env.time", {hour = args.hour or 10.0, settle = true})
call("env.weather", {wind_speed = 0.0})
local s = call("camera.get", {}).pos
local yaw, pitch = args.yaw or 30.0, args.pitch or -18.0
local ticks = args.ticks or 120
local function de()
  local d = call("probe.run", {name = "delta_e"})
  return {mean = d.mean, p95 = d.p95, over_2 = d.fraction_over_2}
end
local function walk()
  call("camera.set", {pos = s, yaw_deg = yaw, pitch_deg = pitch})
  wait_frames(240)
  wait_ticks(1)
  call("player.input", {keys = {"forward"}})
  wait_ticks(ticks)
  call("player.input", {keys = {}})
  return call("camera.get", {})
end

local e = walk()
call("camera.set", {pos = e.pos, yaw_deg = math.deg(e.yaw), pitch_deg = math.deg(e.pitch)})
wait_frames(90)
call("eye.settle", {})
call("reference.build", {frames = 256})
local out = {fresh = {}, after = {}}
for _, n in ipairs({1, 4, 12}) do
  call("camera.set", {pos = e.pos, yaw_deg = math.deg(e.yaw), pitch_deg = math.deg(e.pitch)})
  wait_frames(n)
  out.fresh[tostring(n)] = de()
end

local e2 = walk()
out.after["0 s"] = de()
wait_frames(15)
out.after["0.25 s"] = de()
wait_frames(45)
out.after["1 s"] = de()
out.pose_error_m = math.sqrt((e2.pos[1] - e.pos[1]) ^ 2 + (e2.pos[2] - e.pos[2]) ^ 2 + (e2.pos[3] - e.pos[3]) ^ 2)
out.walked_m = math.sqrt((e.pos[1] - s[1]) ^ 2 + (e.pos[3] - s[3]) ^ 2)
return out
