-- Motion smear probe: how much stale image the temporal history carries while walking and turning.
-- A supersampled reference is built at a pose M with the camera still. The camera then walks
-- through M at walking pace (1.4 m/s, 2.8 m in 2 s) while turning 40 degrees, and the frame drawn at
-- M mid-walk is compared with the reference (CIEDE2000, delta_e kernel). Fresh accumulations of
-- 1, 6 and 24 frames at M give the noise floor for a short history: a moving frame worse than
-- fresh_6 carries stale image. After the walk ends at M's far side, the camera comes back to M and
-- stays, and "settle" shows how fast the frame recovers. Returns numbers only.
-- Caveat: every camera.set starts the history afresh, so the walk here never builds the history a
-- real walk does; walk_ghost.luau walks as the player and measures that.
-- Arguments (args table): hour (default 10), turn_only (turn in place, no walking).
--   lingerctl script scripts/luau/motion_smear.luau --wait
local args = ARGS or {}
call("env.time", {hour = args.hour or 10.0, settle = true})
call("env.weather", {wind_speed = 0.0})
local base = call("camera.get", {}).pos
local mx, my, mz = base[1] + 3.0, base[2], base[3] + 4.0
local yaw_m, pitch = 30.0, -25.0
local function pose(x, z, yaw) _call("camera.set", {pos = {x, my, z}, yaw_deg = yaw, pitch_deg = pitch}) end
local function de()
  local d = call("probe.run", {name = "delta_e"})
  return {mean = d.mean, p95 = d.p95, over_2 = d.fraction_over_2, lum = d.luminance_ratio}
end

pose(mx, mz, yaw_m)
wait_frames(90)
call("eye.settle", {})
call("reference.build", {frames = 256})
local out = {fresh = {}, settle = {}}
wait_frames(240)
-- Fresh histories by the same path a moving frame takes: one frame half a metre aside, then back,
-- so the eye stays as it is (eye.settle would also drop the history, but it snaps the eye too,
-- and the display mapping then shows noise differently).
for _, n in ipairs({1, 6, 24}) do
  pose(mx + 0.5, mz, yaw_m)
  wait_frames(1)
  pose(mx, mz, yaw_m)
  wait_frames(n - 1)
  out.fresh[tostring(n)] = de()
  wait_frames(240)
end
out.still = de()

-- Walk along a heading through M, turning as we go; M is reached at the walk's midpoint.
local yr = math.rad(yaw_m)
local fx, fz = math.sin(yr), -math.cos(yr)
local steps, half = 120, 60
local reach = args.turn_only and 0.0 or 2.8
local function walk(i)
  local t = (i - half) / steps
  pose(mx + fx * reach * t, mz + fz * reach * t, yaw_m + 40.0 * t)
end
walk(0)
wait_frames(120)
for i = 1, half do walk(i); wait_frames(1) end
out.moving = de() -- the frame at M, history built while moving
for i = half + 1, steps do walk(i); wait_frames(1) end
-- Back to M and stay: how long the stale image takes to clear.
pose(mx, mz, yaw_m)
for _, w in ipairs({{"0 s", 0}, {"0.25 s", 15}, {"1 s", 45}, {"3 s", 120}}) do
  wait_frames(w[2])
  local d = de()
  d.label = w[1]
  table.insert(out.settle, d)
end
return out
