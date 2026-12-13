-- Detail-level A/B (R3, B11): at each ring's outer band, the image with the finer level against
-- the image with only the coarser level, from the same still view. CIEDE2000 on ground pixels in
-- the band. Small means a level change there is invisible. Numbers only.
--   lingerctl script.run path=scripts/luau/lod_ab.luau wait=true
local args = ARGS or {}
call("env.time", {hour = args.hour or 12.0, settle = true})
call("env.weather", {wind_speed = 0.0})
local start = call("camera.get", {})
local bands = {{bit = 1, lo = 4.0, hi = 6.0}, {bit = 2, lo = 9.0, hi = 12.0}, {bit = 4, lo = 16.0, hi = 20.0}, {bit = 8, lo = 32.0, hi = 40.0}}
local out = {}
for _, yaw in ipairs(args.yaws or {200, 20, 110}) do
  _call("camera.set", {pos = args.pos or start.pos, yaw_deg = yaw, pitch_deg = args.pitch or -12.0})
  wait_frames(2)
  call("player.input", {keys = {}})
  wait_frames(args.settle or 400)
  call("reference.build", {frames = args.ref or 128})
  local row = {yaw = yaw, bands = {}}
  for _, b in ipairs(bands) do
    call("param.set", {name = "render.tile_skip", value = b.bit})
    wait_frames(args.converge or 300)
    local d = call("probe.run", {name = "delta_e", params = {b.lo, b.hi}})
    -- With nothing skipped the same probe gives the noise floor.
    call("param.set", {name = "render.tile_skip", value = 0})
    wait_frames(args.converge or 300)
    local f = call("probe.run", {name = "delta_e", params = {b.lo, b.hi}})
    table.insert(row.bands, {band = {b.lo, b.hi}, de = d.mean, floor = f.mean, lum = d.luminance_ratio})
  end
  table.insert(out, row)
end
return out
