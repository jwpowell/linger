# 0012: Exposure, white point and colourfulness in the eye model

Date: 2026-12-13. Status: accepted.

## Context

C1 gap 5: our sky reads paler and greyer than the deep blue in the reference photos (o13 sky at
about 45 degrees: sRGB [76, 128, 211]; ours [98, 134, 178]). Two explanations were possible: the
atmosphere is wrong (too much aerosol, wrong ground albedo), or the radiance is right and the way
it reaches the display loses colour.

The radiance checks out. A clear sky's zenith has a correlated colour temperature around 15,000 to
25,000 K, which in linear sRGB is a blue-to-red ratio of about 2.5; near the horizon, around
8,000 K, about 1.3. Our sky is in those ranges. The photos are bluer than any physical sky because
cameras boost saturation, so matching them channel for channel would fake the light (I6).

What the eye model leaves out is a well-measured perceptual effect: colours look more colourful
at higher luminance (Hunt 1952; CIECAM02 scales colourfulness by F_L^0.25). Sunlit desert ground
adapts the eye at about 2,000 cd/m²; a display's middle grey is about 45. At the same chroma the
display shows about 0.7 times the colourfulness the place has. That is a real loss between the
place and the screen, so restoring it belongs in S10.

## Decisions

Three effects a person sees and the eye model (S10) left out, each checked against o41 and o13:

**Colourfulness (Hunt effect).** `eye_map` scales chroma, at constant luminance, by
(F_L(scene) / F_L(display))^0.25 before the display curve, where the scene's adapting luminance is
the eye's adapted level and the display's is its exposure level (below). Clamped to [1, 1.25]:
dim scenes are left to the mesopic blend, which already fades colour, and the display curve's
toe already adds chroma to darks (a cap of 1.6 turned sky-lit shadows navy).

**Chromatic adaptation.** The cones adapt to the colour of the light. `adapt.comp` computes the
daylight on level ground (sun and moon through the air, plus the sky hemisphere from the sky-view
LUT) and `eye_map` applies von Kries scaling in cone space (Hunt-Pointer-Estevez) so that light
looks white, to CIECAM02's degree of adaptation D for the adapted luminance. Lamps are left out of
the white, so lamplight stays warm against the night. Without it, 10:00 daylight on silt came out
with a red-to-blue ratio of 1.34 and all ground looked tan-brown; the pavement close-up is now
[131, 129, 130] against o41's [132, 130, 123].

**Exposure.** The adapted level is displayed at 12.7% of white, where a reflected-light meter
puts a scene's average (calibration K = 12.5, ISO 2720), not 18%. At 18% sunlit silt sat in the
display curve's shoulder and the pavement's grey spread was 0.17 against the photo's 0.27; the
mean now matches the photo (0.51).

Rejected: lowering aerosol or retinting the sky to match the photos (fakes the light); a camera
look curve (a camera, not an eye); full CIECAM02 (surround and white-point terms we have no
measurements to set, for little gain over these three terms).

## Consequences

Radiance, the darkness audit and replay are unaffected; display captures change. The grey spread
of the pavement close-up is still 0.18 against 0.27: the photo's stones are darker, larger and
throw deeper shadows. The same change set darkens the pavement palette toward o41, raises stone
cover to about three quarters, and adds bare patches and stony bands about 1.5 m across
(generator v6).
