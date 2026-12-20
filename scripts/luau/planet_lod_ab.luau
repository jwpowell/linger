-- M2: the image change between planet detail levels. From still views at several heights, the
-- frame with every tile drawn one level coarser (render.planet_coarser = 1) against a supersampled
-- reference of the normal frame: CIEDE2000 over the ground pixels. With nothing coarsened, the same
-- probe gives the noise floor. Every tile changing at once is the worst a descent could show; in
-- flight a few tiles change at a time, over a 16-frame cross-fade. Numbers only.
--   lingerctl script.run path=scripts/luau/planet_lod_ab.luau wait=true args='{"lat":16,"lon":172}'
local args = ARGS or {}
local lat, lon = args.lat or 16, args.lon or 172
local out = {}
for _, pitch in ipairs(args.pitches or {-89, -20}) do
  for _, alt in ipairs(args.alts or {3.0e6, 3.0e5, 3.0e4, 3.0e3, 300, 30, 1.65}) do
    call("fly.goto", {lat = lat, lon = lon, alt_m = alt, heading_deg = args.heading or 60, pitch_deg = pitch})
    call("env.time", {hour = args.hour or 9.5, settle = true})
    call("param.set", {name = "render.planet_coarser", value = 0})
    _call("player.input", {keys = {}})
    wait_frames(args.settle or 240)
    call("reference.build", {frames = args.ref or 128})
    local row = {alt_m = alt, pitch = pitch}
    for _, n in ipairs({1, 0}) do
      call("param.set", {name = "render.planet_coarser", value = n})
      wait_frames(args.converge or 300)
      local d = call("probe.run", {name = "delta_e", params = {0, -1}})
      row[n == 1 and "coarser" or "floor"] = {mean = d.mean, p95 = d.p95, over_2 = d.fraction_over_2,
        lum = d.luminance_ratio}
    end
    local s = call("fly.state", {})
    row.drawn, row.finest = s.tiles.drawn, s.tiles.finest_level
    table.insert(out, row)
  end
end
call("param.set", {name = "render.planet_coarser", value = 0})
return out
