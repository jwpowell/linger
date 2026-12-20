-- M2: the scripted descent from orbit to eye height. Holds forward and Shift, so the player flies
-- at the limit (their own altitude per second) along `pitch` until they stand on the ground, and
-- reports the one-pixel check (fly.check), the tiles, the frame times and any pixel whose radiance is
-- not finite (the nan probe, every frame) on the way. Numbers only.
--   lingerctl script.run path=scripts/luau/descent.luau wait=true args='{"lat":16,"lon":172}'
local args = ARGS or {}
local lat, lon = args.lat or 16, args.lon or 172
call("fly.goto", {lat = lat, lon = lon, alt_m = args.alt_m or 14.0e6, heading_deg = args.heading or 60,
  pitch_deg = args.pitch or -89})
call("env.time", {hour = args.hour or 9.5, settle = true})
wait_frames(args.settle or 120)
call("fly.state", {reset = true})
if args.check ~= false then call("fly.check", {start = true}) end
local f0 = call("ping", {}).frame
_call("player.input", {keys = {"forward", "brisk"}})
local most = {drawn = 0, resident = 0, fading = 0, queued = 0, starved = 0, coarsened = 0, structures_mb = 0}
local worst_wait, worst_build, frames, s = 0, 0, 0, nil
local nan = 0
local log = {}
repeat
  -- The nan probe runs over these frames: it is the wait.
  local n = call("probe.run", {name = "nan", frames = args.every or 6})
  nan += n.radiance + n.history
  frames += args.every or 6
  s = call("fly.state", {})
  for k, v in most do most[k] = math.max(v, s.tiles[k]) end
  if #log == 0 or s.alt_m < log[#log].alt_m * 0.25 then
    table.insert(log, {alt_m = s.alt_m, drawn = s.tiles.drawn, finest = s.tiles.finest_level, queued = s.tiles.queued})
  end
until s.walking or frames > (args.limit_frames or 60 * 180)
_call("player.input", {keys = {}})
wait_frames(60)
local last = call("fly.state", {})
local t = call("timings", {since_frame = f0})
local check = args.check ~= false and call("fly.check", {stop = true}) or nil
return {
  landed = s.walking, seconds = frames / 60, nan_pixels = nan, ground_m = last.ground_m, alt_m = last.alt_m,
  check = check, most = most, wait_max_ms = last.tiles.wait_max_ms, build_max_ms = last.tiles.build_max_ms,
  built = last.tiles.built, meshes = last.tiles.meshes, timings = t, log = log,
}
