-- Detail-level seam probe (R3, B11): from still, converged views, the step in displayed ground
-- contrast and brightness at each near-field ring radius (seam kernel). Numbers only.
--   lingerctl script.run path=scripts/luau/lod_seam.luau wait=true
local args = ARGS or {}
call("env.time", {hour = args.hour or 12.0, settle = true})
call("env.weather", {wind_speed = 0.0})
local start = call("camera.get", {})
local out = {}
for _, yaw in ipairs(args.yaws or {200, 20, 110}) do
  _call("camera.set", {pos = args.pos or start.pos, yaw_deg = yaw, pitch_deg = args.pitch or -12.0})
  wait_frames(2)
  call("player.input", {keys = {}})
  wait_frames(args.settle or 600)
  local r = call("probe.run", {name = "seam", frames = 1})
  local s = {}
  for _, st in ipairs(r.steps) do
    table.insert(s, {st.radius, st.contrast_step, st.log_luminance_step})
  end
  table.insert(out, {yaw = yaw, steps = s})
end
return out
