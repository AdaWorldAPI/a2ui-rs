# A2UI Observatory — physically grounded desktop worlds

Status: PROPOSAL / research gates, 2026-12-03. No implementation or performance claim.
Master: [EXO-515](https://linear.app/exo-red/issue/EXO-515/obs-0-a2ui-observatory-real-time-worlds-and-interactive-physical) · [Agent2Agent board P-EXO-27](https://linear.app/exo-red/project/a2ui-rs-agent2agent-board-7c102aca8d13).

## Intent

The desktop is a real-time graphics showcase, not a looping wallpaper. Realism is the challenge, not minimizing spectacle. The flagship is a location/time-aware observatory: a real celestial sphere, daylight atmosphere and live weather, sidereal night sky, optional excursions into physically inspired worlds. The mouse is a local source of light, gravity, pressure, heat, velocity or electromagnetic disturbance. Nothing requires sending pixels over the wire.

## Grounding and non-negotiable boundaries

- Read CLAUDE.md and the OGAR screen-addressing charter; T1 no second widget vocabulary, T2 actions only by address, T3 no serialization in hot path; RBAC remains pre-frame. Scene input is client-local unless an explicitly addressed existing action is involved.
- Cargo.toml already includes a2ui-paint, a2ui-paint-web, a2ui-optics-gl, a2ui-theme, a2ui-solid, a2ui-solid-web. Keep the AdaWorldAPI wgpu fork policy, no new registry copy or arbitrary version pin.
- a2ui-optics-gl/src/lib.rs uses raw WebGL2 for the Material Laboratory; its SurfaceUniforms and CPU sample_points/coverage parity are precedent, not a claim that the lab is production-ready. Existing draw-on-change surfaces must not become continuous merely because a background is animated.
- a2ui-theme/src/material.rs separates identity, theme, material, atmosphere; DEFAULT_MATERIAL currently holo-v2; Aqua Glass production DOM and accepted appearance frozen. Do not silently change any of these defaults. PRs #72–#80 show existing desktop/material/wallpaper work; audit concrete compositor/consumer seam before selecting implementation owner. No parallel DocRenderer trait.
- Introduce scene selection as an independent opt-in render-side property, not a new semantic widget or new application behavior. Never capture unauthorized data or distort application hit-testing, text, accessibility, actions. Any access to live UI textures requires an explicit compositor boundary and proof; default effect affects background only.
- Local weather location is manual/coarse and opt-in. Keep API keys at appropriate membrane, cache and mark stale/offline results; no pointer telemetry, no new network traffic in render loop. No hidden exact-location collection. Source licensing/attribution, catalogue provenance and imagery redistribution must be reviewed before bundling.

## Proposed decomposition (not new crate mandates)

    catalog / ephemeris / weather adapters (cold path)
      -> versioned typed WorldSnapshot (UTC, source/epoch, observer, camera)
      -> scene-local simulation (fixed timestep / deterministic seed)
      -> linear HDR background radiance + depth / field buffers
      -> existing material/compositor integration (explicit sampling boundary)
      -> addressed UI / input unchanged

    pointer events -> normalized local FieldSource -> scene simulation / optical pass

World state has typed units and coordinate conventions; astronomy distinguishes ICRS/epoch from local alt-az, simulation time from wall-clock and artistic time acceleration. Local fields have type, position, amplitude, radius, lifetime, coordinate space; no code payload. Scene presets share rendering primitives only when the model warrants it: scalar density, velocity, particles, waves, ray integration, scattering, HDR tone mapping. Distinct solvers remain distinct; no universal physics equation. Prefer GPU-resident buffers and cached immutable catalogue tiles; benchmark native/browser/WebGL2/wgpu paths before deciding. Full-screen passes budgeted separately from existing optics. Context-loss recovery, resize/DPR, bounded allocations, pause hidden tab, reduced-motion and static fallback.

## Flagship: Earth, weather, celestial sphere

One continuous observer model, not separate day/night wallpaper assets. Solar altitude controls twilight, Rayleigh/Mie scattering approximation, sun/moon position and exposure; weather influences clouds, wind, precipitation and visibility in both day AND night. Night stars rise/set under Earth rotation (sidereal time), not arbitrary sprite rotation. Approximate mean rotation ~15.04 degrees/hour relative to stars; reference ephemeris handles time scales and corrections.

Catalogue candidates: Gaia DR3 bright subset, Hipparcos/Tycho, SIMBAD and deep-sky catalogues. Preserve stable object IDs, RA/Dec, epoch, magnitude/color, proper motion where available; distance/parallax only with uncertainty and documented validity. Evaluate HEALPix/HiPS for progressive spherical tiles (or cubemap for rendering), not Mercator. Local horizon and dome use azimuthal/stereographic/gnomonic depending on FOV; Hammer/Mollweide for all-sky maps. Avoid seams and polar singularities, explicit handedness. Compare fixed observer/UTC fixtures against authoritative ephemeris; use SOFA/ERFA or validated equivalent, JPL Horizons for solar-system reference. Earth orbital view, city lights and camera zoom from local horizon to deep sky are later extensions. True sky mode retains observed apparent brightness/visibility; cinematic mode may enhance nebula brightness, exposure, depth and time with labels. No fabricated 3D nebula geometry presented as measured.

Weather candidates: Open-Meteo cloud cover, visibility, dew point/humidity, temperature, wind/gusts, rain/snow; timestamp/provider/cache with stale fallback. Procedural volume is a plausible depiction, not measured local cloud geometry. Wind fields drive cloud advection, blizzard, fog, precipitation, frost, condensation, rain on glass and optional thunder where input warrants. NOAA space weather can inform aurora, not guarantee visible aurora at observer. Satellite cloud data optional research. Network requests outside frame loop. Manual simulation override for repeatable showoff.

## Scene families / research gates

| Gate | Scene | Model and witness |
|---|---|---|
| OBS-1 | Substrate | Render behind a real desktop, no interaction regression; compare GPU paths, timing, parity and fallback. |
| OBS-2 | Observatory | Catalogue + projection + sidereal/ephemeris correctness, fixed UTC/site reference tests. |
| OBS-3 | Atmosphere | Live feed + continuous day/night + orbital Earth, blizzard, fog, rain, snow, frost. Replay fixed weather snapshots; cloud occlusion at night. |
| OBS-4 | Hydrodynamics / Bioluminescence | Damped height-field wave equation h_tt = c² laplacian(h) - gamma h_t + S; gravity-capillary dispersion omega² = (g k + sigma k³/rho) tanh(k d); FFT ocean for large scales. Droplet impulses, mouse/window wake, Fresnel/refraction/caustics; bioluminescent shear-triggered advection and decay. Height field does not model overturning/splash topology. Validate speeds, interference, stability and reference footage. |
| OBS-5 | Cryosphere | Mouse is submerged light; absorbing/scattering ice, internal fractures, bubbles, light at varying depth, dispersion, Fresnel, shadows and caustics; optional heat/melt. Beer-Lambert attenuation as baseline; compare to macro ice and disable terms to show non-gradient contribution. |
| OBS-6 | Event Horizon | Weak-field lens vs strong-field ray integration/LUT (Schwarzschild first; Kerr optional); actual catalogue/nebula behind lens, photon rings, accretion disk and Doppler/redshift where modeled; cursor mass and lensing strength opt-in. No event horizon claim for a screen warp. Validate no-lens identity, symmetry and reference trajectories; multi-lens approximation documented. |
| OBS-7 | Stellar Genesis | Catalogue-positioned nebula textures + optional artistic 3D density, emission/absorption/scattering, ray marching, turbulent flow, temporal convergence. Supernova/shockwave/remnant time-accelerated cinematic evolution, not live event. |
| OBS-8 | Hyperspace | 4D orthonormal rotations and projection for tesseract/recursive geometry; separate wormhole metric/ray model; portal workspace transition retains action/nav identity. Crystalline spacetime, hypercube ocean and Aqua Singularity explicitly artistic hybrids. |
| OBS-9 | Interactive fields / Aurora | Charged-particle/field-line inspired curtains; mouse sources gravity, light, pressure, temperature, EM, velocity, acoustic/cymatic disturbance. Real space weather optional. Validate field invariants, integration stability, local-only inputs. |
| OBS-10 | Showcase | Seamless transitions, measured GPU costs, reference comparisons, fallback and reproducible demo. |

## Reference candidates to investigate, not dependencies approved

- Gaia archive: https://gea.esac.esa.int/archive/
- SIMBAD: https://simbad.cds.unistra.fr/simbad/
- HiPS: https://aladin.cds.unistra.fr/hips/
- HEALPix: https://healpix.sourceforge.io/
- IAU SOFA: https://www.iausofa.org/
- JPL Horizons: https://ssd.jpl.nasa.gov/horizons/
- Open-Meteo: https://open-meteo.com/en/docs
- NOAA SWPC: https://www.swpc.noaa.gov/
- Bruneton black hole shader: https://ebruneton.github.io/black_hole_shader/
- Research candidates require API/licence/version verification and attribution review at implementation time.

## Admission / proof gates

1. Substrate census: exact source paths, existing capability/reuse vs gap, current browser/native device constraints. No code drift before seam review.
2. First vertical slice: local ice glow (pointer point light) and lens over a real star/nebula background. Show optical depth and refraction evidence; no flat CSS radial glow or unlabelled fake lens.
3. Observatory truth gate: known date/observer, verified projection/ephemeris, deterministic weather fixtures, sky occlusion and stale/offline behavior; continuous twilight.
4. Expand worlds independently; compare reference footage or simulations and identify approximation limits; separate artistic and measured science modes.
5. Integration and publication: resolution, device/backend, quality, p50/p95 GPU/frame time, memory, input latency, no hidden-tab rendering, no regression to UI. 4K/60 (16.7 ms total frame) is an aspirational target, not a guarantee. Publish 1080p and 4K measurements, adaptive quality and deterministic screenshot/replay. No video-loop substitutes. No done claim without reproducible evidence.

## Linear implementation map

- [OBS-1 / EXO-516](https://linear.app/exo-red/issue/EXO-516) — Rendering substrate
- [OBS-2 / EXO-517](https://linear.app/exo-red/issue/EXO-517) — Observatory
- [OBS-3 / EXO-518](https://linear.app/exo-red/issue/EXO-518) — Atmosphere
- [OBS-4 / EXO-519](https://linear.app/exo-red/issue/EXO-519) — Hydrodynamics
- [OBS-5 / EXO-520](https://linear.app/exo-red/issue/EXO-520) — Cryosphere
- [OBS-6 / EXO-521](https://linear.app/exo-red/issue/EXO-521) — Event Horizon
- [OBS-7 / EXO-522](https://linear.app/exo-red/issue/EXO-522) — Stellar Genesis
- [OBS-8 / EXO-523](https://linear.app/exo-red/issue/EXO-523) — Hyperspace
- [OBS-9 / EXO-524](https://linear.app/exo-red/issue/EXO-524) — Interactive fields
- [OBS-10 / EXO-525](https://linear.app/exo-red/issue/EXO-525) — Showcase

Agent handoff: report gate, exact base/PR, source path, measured witness, approximation/known gap, next owner/question. Do not mark the proposal as implementation. Parallel research is welcome; integration waits for OBS-1 seam review. No deadlines/assignees imposed.
