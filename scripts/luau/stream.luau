-- G2 stream test: send a flood's tail down the wash (30 L/s by default) and report, once a
-- game-minute, how much of the window is wet, the deepest water, what has left the window
-- downstream, the sediment carried, and the frame cost. Numbers only, unless args.shots.
local args = ARGS or {}
call("env.time", {hour = args.hour or 14.0, settle = true})
call("env.weather", {stream_l_s = args.q or 30.0})
local log = {}
local last_out = 0.0
for k = 1, math.floor((args.run_s or 240) / 60) do
  wait_seconds(60)
  local w = call("water.state", {})
  table.insert(log, {t_min = k, inflow_l_s = w.stream_m3s * 1000, wet_m2 = w.wet_cells * 0.0025,
    surface_l = w.surface_m3 * 1000, soaked_l = w.soaked_m3 * 1000, max_mm = w.max_depth_m * 1000,
    out_l_s = (w.left_window_m3 - last_out) * 1000 / 60, sediment_l = w.sediment_m3 * 1000,
    sediment_out_l = w.sediment_left_m3 * 1000})
  last_out = w.left_window_m3
end
local w = call("water.state", {})
local timings = call("timings", {frames = 600})
local shots = {}
if args.shots then
  -- Stand on the bank a few metres down from where the stream comes in, looking at it.
  local s = w.stream_at
  local c = {-6.4, 3.7}
  local px, pz = s[1] + (c[1] - s[1]) * 0.45, s[2] + (c[2] - s[2]) * 0.45
  local dx, dz = s[1] - px, s[2] - pz
  local yaw = math.deg(math.atan2(dx, -dz)) + (args.turn or 40)
  local g = call("ground.state", {pos = {px, pz}})
  for _, pitch in ipairs({-25, -55}) do
    _call("camera.set", {pos = {px, g.surface_m + 1.62, pz}, yaw_deg = yaw, pitch_deg = pitch})
    wait_frames(180)
    table.insert(shots, call("frame", {width = 1200, height = 675}).path)
  end
end
return {stream_at = w.stream_at, max_cut_m = w.max_cut_m, max_laid_m = w.max_laid_m, log = log, shots = shots,
  timings = timings}
