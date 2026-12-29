> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# One visibility integral for MicroVoxel

Research decision · 27 December 2026 · Earth 6.8, local 6.8-changes working tree

**Decision after testing** — Keep the [adaptive meadow renderer](AA_68.md#vertical-meadow-stability) for play. The [perspective cache](#follow-up-experiment-on-reusing-perspective-visibility) was too costly even on short preplanned translations. The integral below remains a reference for validating future approximations.

### Original proposal

**Keep the world and traversal infrastructure. Replace the distance-weighted meadow answer with an integral over the visible parts of the actual seeded world.** Try this first on the rising meadow and a player-built screen. Keep the statistical model as a performance baseline and candidate work predictor. Admit shortcuts to the strict path only when their result can be proved equivalent for the current query.

[Implementation results](#implementation-results--27-december-2026) now follow the original research recommendation. The prototype tests the mathematical seam guarantee on a bounded volume. Use it as a reference while the cost of general perspective remains too high for game integration.

## What the earlier measurements tell us

* The [rise diagnostic](../../output/engine/eval/flowers-rise/NOTES.md) used seed 3744885251, 85° down, 60° vertical FOV and fixed sunlight. Around 74 m, 1280 × 720, moving just 0.2 mm per frame, mean absolute frame-to-frame change in green excess G − (R+B)/2 was 5.144 display codes with adaptive sampling, 1.032 with frozen base phase, and 0.020 with a fixed single ray. This is a screen-space stability measurement. The single ray can be consistently wrong. Freezing phase increased error in a separate 360p comparison.
* In the [trace shader](../../renderer/src/bin/volume_fbm/trace.wgsl), the ordinary adaptive terrain branch limits extra detail sampling below 1.6 projected cells under its hit and contrast conditions. Meadow filtering ramps from 2 to 4.5 cells. For forward depth z, pitch p, image height H and vertical FOV θ, projected width in cells on a facing plane is f = 2z tan(θ/2)/(Hp). At 720p that puts 1.6 and 2 at 62.4 and 77.9 m. Near the centre at 74 m, f ≈ 1.9. Slope, actual hit depth and sample selection matter. The worst recorded phase sensitivity occurs where real shoots still dominate. Extending the blend might hide it while changing flower colour. The data implicate sampling and reconstruction and do not isolate a unique cause.
* In [the previous visibility study](OPTICS_68.md#what-the-math-can-resolve), coarse bounds already resolved 847 of 960 selected pixels at 768 m on a finite 16 × 16 grid of directions per pixel. Four times finer linear control spacing resolved zero additional whole pixels. All 109 partially covered pixels still had interval width above 1/255. Projecting native occupied runs matched the discrete reference, but required checking 106,752 page boxes and projecting 947 runs across this fixture. These were selected blocks, without full lighting. **Focus the next experiment on mixed pixels and candidate cost.**
* [Prior adaptive controls](OPTICS_68.md#appearance-and-cost) on the Radeon 760M measured 720p Flowers at 14.97 ms median with native vegetation and 14.47 ms with the revised meadow. Cliffs went from 19.97 to 11.57 ms. Revised 1080p Sound measured 28.69/32.09 ms median/p95. Preserve both the expensive views and the small-gain views in comparisons. No evidence yet says that integrating arbitrary visibility will retain those savings.

## A precise target

Freeze the seed, ordered edits, objects, lighting, camera, exposure and display transform. For screen location u and pixel i, let Kᵢ ≥ 0 have integral one. Use a unit-area box first. Let L(u) be linear radiance reaching the eye along u, including the actual first visible surface, its illumination, atmosphere and background. Then

    Iᵢ = ∫ Kᵢ(u) L(u) du
    displayᵢ = Q(D(Iᵢ))

D includes the chosen display mapping and Q the final quantization. Filtering encoded RGB can bias foliage and shadow colour. For a finite shutter add a normalized time integral over the evolving camera and world. Pick the shutter explicitly. A rolling history of previous pixels is a different signal.

For a finite opaque voxel scene viewed from free space, projected edges normally have zero image area. Under smooth camera motion, almost every direction then sees a continuously varying radiance locally, assuming continuous shading away from those boundaries, no depth ties over positive area, and bounded radiance. Dominated convergence gives continuity of Iᵢ. This does not require a continuous terrain density or smooth voxel normals. It does require handling clipping, coincident surfaces, world changes and lighting consistently. Direction quantization, output codes and frame sampling introduce their own steps. A blast can legitimately change a whole pixel. A camera moving 33.3 m per frame can reveal a whole valley between frames.

Even perfect area coverage with a box filter leaves some spatial frequencies above the display's Nyquist limit. For example its 1D frequency response at 0.75 cycles/pixel is sin(0.75π)/(0.75π) ≈ 0.30. A separable tent of radius one pixel retains about 0.09 there, at the cost of some softness. Compare both using the same visible polygons and piecewise polynomial moments. Keep the same kernel across the entire image and all depths. Neither kernel eliminates all aliasing. Spatial integration, temporal sampling and representation seams are three separate problems.

## What two renderers would have to prove

Let A(s) and B(s) be answers along a continuous camera path with a hard switch at s₀. Assuming continuous branches, continuity at the switch requires and suffices that A(s₀) = B(s₀). A smooth blend F = (1−w)A + wB instead gives

    F′ = (1−w) A′ + w B′ + w′(B−A).

Cubic smoothstep across width d has peak |w′| = 1.5/d. Even two constant answers can produce a visible moving colour band. Zero endpoint slope removes an endpoint kink. It puts no useful limit on the discrepancy. Agreement exactly at a switch also says nothing about fading a window out just before it.

Consider black slats against white sky. Each of two layers covers half a pixel. Align them and half the sky remains. Offset them to fill each other's holes and no sky remains. Multiplying mean transmissions predicts one quarter in both cases. Any method receiving only these identical means has worst-case error at least one quarter in linear intensity. The lost term is covariance, E[T₁T₂] − E[T₁]E[T₂]. See the [local layer tests](../../world/src/layer_coverage.rs) and [Zhou et al., 2025](https://mangosister.github.io/scene_agn_site/).

More generally, arrange N independently black or white subregions and allow a foreground aperture to isolate any one. For exact real-valued integrals, two different patterns cannot share a self-contained summary because an aperture can distinguish them. There are 2ᴺ patterns, requiring at least N bits in the worst case, or access to the source. This is a storage argument for arbitrary queries. It leaves ample room for compression of typical worlds, finite display precision and fast special cases. It rules out a universal small set of density, colour and direction averages as an exact replacement for arbitrary construction.

## A constructive seam guarantee

For each subpixel direction u describe a segment by its premultiplied contribution R(u) and transmission T(u). For opaque geometry, T is one on holes and zero on hits. Lighting is evaluated for the same full world even when geometry is grouped differently. For front segment A and back segment B, define

    A ∘ B = (Rₐ + Tₐ Rᵦ, Tₐ Tᵦ).

With three segments the radiance is Rₐ + Tₐ Rᵦ + Tₐ Tᵦ R𝚌 in either grouping. Transmission is Tₐ Tᵦ T𝚌. Empty space is (0,1). Composition is associative point by point. **Integrate after resolving overlap.** An implementation can accumulate a surface contribution immediately once its visible portion is known.

Consequently a parent that supplies exactly its children's ordered composition can replace them at any camera position. Induction makes the resulting image independent of every such hierarchy decision, including decisions taken differently on adjacent pixels or frames. For a given query it suffices to reproduce the weighted visible contribution over the incoming uncovered region and pass the same remaining region to the background. A colour for the entire parent square alone cannot satisfy that contract. Two implementations can therefore coexist and even switch abruptly without introducing a transition in the mathematical image. They can still share the same sampling defect if they integrate only a fixed set of directions.

### How to compute it directly on native blocks

1. **Split space on integer grid planes.** Recursively visit the half containing the eye first, even for a whole tile of perspective directions. Any ray that passes through both child interiors must cross the split once, from the eye side. Rays hitting only one side impose no order constraint. On-plane eyes and shared edges need canonical half-open ownership. This gives valid front-to-back traversal for a disjoint grid partition without sorting block centres.
2. **Carry the still-visible screen region U.** Start with the support of the pixel filter, or share traversal across a tile. Skip certified empty nodes. Clip candidate boxes to the view and positive depth. For solid boxes project the eye-facing entry faces, intersect with U, integrate their contributions, and subtract the covered region. Interior faces shared by solids must contribute nothing. Subdivide mixed nodes. A full solid node can terminate visibility but may still need native face detail for material, normal, occlusion or illumination. Keep each run in its ordered partition or resolve relative depths explicitly.
3. **Use planar projection.** Write x = o + t d(u) with unnormalized d affine in screen coordinates. A plane n·x = b has reciprocal depth 1/t = n·d(u)/(b−n·o) when the denominator is nonzero. Thus depth-order changes between two planar faces occur on a line. For a box, eliminate positive reciprocal depth from its half-spaces as in the [perspective experiment](../../world/src/perspective_coverage.rs). Keep continuous polygons where needed. For a box kernel and constant lit face, a clipped polygon contributes its signed area from the shoelace formula times radiance. Account for holes. This uses temporary screen boundaries directly from voxel coordinates and requires no stored terrain mesh.
4. **Separate coverage from expensive lighting.** Share shading only when the contribution is identical or bounded. For a hard directional sun, intersect visible receiver fragments with blocker projections onto the receiver plane, then integrate lit and shadowed pieces separately. Cache visibility for a static sun with proper blocker dependencies. For soft shadows, procedural lighting and view-dependent BRDFs, either integrate their variations or bound them. Multiplying mean flower colour by mean light loses the correlation between bright petals and shaded leaves. [Heitz and Neyret](https://diglib.eg.org/server/api/core/bitstreams/85ed6867-869b-420c-9682-9e251495b913/content) explain the visibility dependence of filtered appearance.
5. **Handle separate transforms.** A rotating aircraft can interleave in depth with a tree. World-grid order alone does not sort it. Clip transformed voxels to disjoint spatial partitions or split overlapping projected regions along reciprocal-depth equality lines and retain the front contributor. Give coplanar ties a deterministic owner. Straight-through attenuation fits the composition rule. Refraction changes the continuation direction and requires a richer transport calculation. The opaque proof does not establish correctness for the current water shader.
6. **Bind every answer to current dependencies.** Resolve base data, placements, removals and moving bodies before accepting coverage. A cut may expose a deeper surface, daylight or a distant wall. Invalidate affected visible columns, enclosing summaries and shadow dependencies, including off-camera blockers. A stale result is unusable until revalidated. Missing data must trigger current-source evaluation, refinement or a reported readiness failure. Streaming an incomplete world or clipping it at 6 km can still create a boundary independent of this proof.

The mathematical identity assumes exact arithmetic. GPU clipping, floating-point accumulation order and stateful post-processing can break it. Use local coordinates, shared edge rules, conservative rounding, reproducible accumulation or validated error intervals. If history, exposure, motion vectors or depth affect later frames, their relevant state also needs equivalence or revalidation. Treat history as a prediction in the strict experiment.

### A less expensive way to get exactly the same displayed result

Partition the filter support into disjoint pieces with known nonnegative weights wⱼ. Bound each piece's true mean linear radiance per channel by [lⱼ,hⱼ]. Include every possible background behind an uncertain edge. Then

    L = Σ wⱼ lⱼ      H = Σ wⱼ hⱼ      L ≤ I ≤ H.

If known contributions are exact and the rest has weight a with radiance in [0,M], interval width is at most aM. Accumulate uncertainty across the whole pixel. Many individually tiny stems can matter together. Refine high-weight, high-contrast uncertainty first. Reuse a parent answer if its exact transfer suffices, or stop if the **entire** output interval maps to one display code in every channel. For a fixed channelwise monotone transform this means Q(D(L)) = Q(D(H)). For coupled or spatial processing propagate a bound through the whole relevant transform. Include numerical errors.

This proves equality to the specified quantized reference for the current output, including a shortcut that used different internal arithmetic. Interval width below one code alone is insufficient since it can straddle a rounding threshold. Near ties may require an exact fallback or an explicit unresolved status. Even a tiny nonzero error tolerance cannot establish universal imperceptibility. A midpoint with half-width ε bounds single-frame error by ε and excess frame-to-frame difference by 2ε. That is a useful secondary benchmark.

[Greene's error-bounded antialiasing](https://tr.soe.ucsc.edu/sites/default/files/technical-reports/UCSC-CRL-95-27.pdf#page=82) is a direct precedent for analytic integration and interval refinement. The proposed screen-code test is conditional on valid bounds. The current full Earth shader has no such proof.

## First target for MicroVoxel

**Start with an exact meadow calculation whose failure modes we can predict.** For strictly vertical orthographic viewing, axis-aligned footprints and fixed piecewise-constant lit top cells, store the actual first-visible colour C(x,z) of each native column, including edits and shadows. Include the background on misses. Define S(a,b) as the double integral of C from the grid origin to (a,b). Inside a cell, S is bilinear because the added strips have linear area and the corner has product area. The four grid-corner prefix values therefore give S at any fractional coordinate exactly in real arithmetic.

    mean([a,b] × [c,d]) = (S(b,d) − S(a,d) − S(b,c) + S(a,c)) / ((b−a)(d−c))

This takes four prefix evaluations after preprocessing, for a fraction of a voxel or thousands. Two adjacent footprint integrals add because the shared boundary terms cancel. A cut recomputes the column from the volume below, keeping all hidden layers in the authoritative source. Use small page-local sums with an aggregate tree to limit update costs and cancellation. A single global prefix table would have costly edits. This builds on [Crow’s summed-area tables](https://doi.org/10.1145/964965.808600). The result is a useful exact special case and test oracle.

**The real climb needs perspective.** Through a vertical extent h, a ray at angle α from vertical travels h tan α horizontally. Across the [11-cell shoot limit](../../habitat/src/highlands_shoots.rs), the centre ray 5° from vertical travels up to 0.96 cell horizontally. At 35° it is 7.70 cells. Slopes and taller objects increase the relevant height span. Even a camera pointing straight down has oblique edge rays.

For the actual 85° replay, intersect each tile beam with both boundaries of a conservative local height slab. When every ray crosses both planes in front of the eye, the convex hull of the two projected footprints on the horizontal grid bounds candidate columns throughout the slab. Use an enclosing grid box for a cheap first pass. Pull compact occupied vertical runs with true materials from those columns. Include sources rooted outside the tile whose geometry reaches it. Clip their projections against the unresolved area, keep their true entry depths, and continue through any remaining gaps. The slab limits candidates only. Use the general volume traversal if no tight slab exists. An overhang, wire or second floor must not be collapsed to a top view.

As a scale estimate, near the 74 m centre one facing pixel spans about 1.9 cells and an 8 × 8 tile about 15 cells across before tilt, yaw, depth variation and the vegetation sweep. Many pixels can share column generation and projection. Test both 4 × 4 and 8 × 8 tile sizes. Bound whole pixels as fully covered, empty or mixed with conservative edge tests. A 64-bit tile map can flag 64 pixels for processing. It cannot prove continuous area from 64 centre samples. Only the mixed work queue needs geometric clipping for coverage. Interior shading may still vary.

The hard limit is distant fragmentation. At 1080p, 60° vertical FOV and 6 km, one facing pixel spans roughly 103 cells across, over 10,000 top cells before accounting for overlap. A flat regular patch is cheap with prefix sums. A thicket viewed through a slatted wall can produce many separate fragments. Two crossed sets of n thin bars can produce order n² visible holes. Explicitly enumerating them is expensive. Track fragments, queue pressure and memory traffic and never silently discard overflow. [Analytic Visibility on the GPU](https://www.cg.tuwien.ac.at/research/publications/2013/Auzinger_2013_AnaVis/) and [vectorized visibility](https://sites.cs.ucsb.edu/~lingqi/publications/paper_vectorization.pdf) provide precedents for the clipping step and its difficulties. Their results give no timing prediction for this world.

## Ranked engineering choices

| Priority | Decision | Benefit | Main risk |
|---|---|---|---|
| 1 | Prototype shared tile traversal, exact run projection and analytic boundary coverage over the current native source | Retains actual flower placement, holes and thin construction. Avoids solving whole primary rays repeatedly on coherent patches | Fragmentation, shader divergence, precision and cache production |
| 2 | Add exact local summaries for special cases and conservative output bounds elsewhere | Can skip whole regions without any appearance handoff | Loose bounds may leave most mixed pixels for the expensive path |
| 3 | Keep the seeded statistical estimate as a work predictor and compare against it | Can prioritize dense or uncertain patches. A bad prediction costs time without changing output if proof still governs acceptance | The predictor itself may cost more than it saves. Remove if so |
| 4 | Evaluate directional appearance aggregation only as a separately labelled approximation | Potentially the strongest far-field cost reduction in dense natural scenes | Spatial correlation, lighting updates and arbitrary new openings defeat a universal seam claim |
| 5 | Rely on a broader blend, additional jitter or long-lived history | Cheap controls for comparison | Cannot satisfy the strict criterion. History is vulnerable at reveals and resets as discussed in [the TAA survey](https://www.leiy.cc/publications/TAA/TemporalAA.pdf) |

Retain native classification, empty-space proofs, queues, seeded habitat and edit semantics. Re-prove skips against the new target. The current [meadow transfer](OPTICS_68.md#continuous-meadow-visibility) uses four proposals, an empirical width ramp, a global edit region and a runway opt-out. Its existing skip equivalence concerns that transfer. It cannot certify equality to the new integral. Replace the edit-wide appearance switch with local invalidation. Avoid treating whole classes such as vegetation as inherently statistical and construction as inherently exact.

## What would change the decision

1. **Prove the building blocks.** Extend the existing optics and flora cases under `./eval quick`. Use independently computed polygon areas or rational axis-aligned integrals, aligned and offset screens, a one-cell wire, a constructed aperture revealing a flower, a tunnel, a moving wing, and a cut revealing a lit surface. Force different hierarchy cuts, tile origins, residency and edit orders that give the same final world. Check actual bounds contain the answer. Force both algorithms on identical inputs and compare final codes and any reused state.
2. **Measure motion separately.** Through `./eval visual` compare against a converged native spatial reference, checking convergence beyond reference16 on difficult crops. Start with flat materials and history disabled, then add coloured lighting, shadow changes, and history one at a time. Replay the rise, lateral drift, oblique grazing views, runway, bank, stop, reverse, destructive edits and 1,000 m/s approaches. Include new seeds. Inspect consecutive changes in the signed candidate-minus-reference residual, green bias, worst coherent patch, edge displacement and lost openings. A fixed wrong image can score perfectly on raw stability.
3. **Try to disprove viability early.** Through `./eval perf` measure candidate gathering and visibility alone first, then total frame cost with shading, regeneration, cold streaming and destruction. Compare native adaptive and current meadow adaptive on the same hardware, resolution, range and camera manifests. Report median, p95, worst stall, memory, unresolved fraction, cache rebuilds, per-tile run counts and long queues. If gathering alone exceeds the current full-frame time on difficult routes, stop scaling that design and change the representation or indexing before adding lighting.
4. **Decide honestly.** Equal output on tested frames can expose errors but cannot establish a universal guarantee. The proof depends on exact operations or verified bounds and a valid fallback for every supported input. If that path misses real-time goals, retain it as a reference. Offer any bounded approximation as an explicit quality tradeoff. Never classify an unresolved frame as certified.

The bet worth making is that coherent native runs, shared visibility and a few exact integrals can resolve enough of the frame cheaply. Dense oblique vegetation under changing light is the case most likely to defeat it. The current evidence supports testing this bet before replacing the engine.

## Implementation results · 27 December 2026

The first [CPU integrator](../../renderer/src/unified/mod.rs) and [Vulkan candidate](../../renderer/src/unified/visibility.wgsl) are opt-in in the worktree engine. See the [evaluation commands](../../EVALUATION.md#unified-visibility-study). Keep the normal game renderer enabled. The bounded experiment establishes an image target and exposes the performance problem of integrating all fragments.

### Why a changed grouping should give the same picture

Consider a camera looking down into the top of a rectangular volume of opaque cells. The current domain requires the whole view to enter through that top, the eye to be higher than the volume and all rays to have a downward component. The volume can contain arbitrary cavities, stems, suspended layers and placed blocks. Leaving it gives the specified background. It stores colours with fixed lighting on each face. It is a three-dimensional volume even when a column contains many disjoint runs.

Let b be the positive downward component of the unnormalized ray, and d the horizontal component along a chosen step direction, both affine in pixel position. At a side plane a horizontal distance s from the eye, the ray has dropped s b / d. It reaches that side before the top of a run at vertical drop h precisely when

    s b − h d < 0.

The analogous X-before-Z test is sₓ d_z − s_z dₓ < 0. These are straight line cuts in the image. Partition by signs of direction first. Each step divides the current polygon among the first sides it crosses and any part reaching the run top. On entering a neighbouring column split again at occupied endpoints. This preserves holes between runs. Only the intersected part of each lit face contributes its area times radiance. No random sampling, frame history or distance ramp is used.

Each interior direction belongs to exactly one child after clipping except on zero-area boundaries. Consequently summing its pieces commutes with tile and pixel subdivision in real arithmetic. A voxel with all five possible entry faces blocked can share the run above it because the first cell along a ray from outside always has an exposed entry face. Retain its occupancy so floating-point edge slivers cannot leak into an invented void. All exposure and shadow queries read the complete source before culling. Changing an edit currently requires building a fresh snapshot. The same argument does not permit reusing stale runs. The swept tile bound covers both ends of the frustum, with a one-cell margin, so it can skip a proven empty prefix.

The separate [integer prefix calculation](../../renderer/src/unified/overhead.rs) is exact for area sums with 1/1024-cell endpoints and Q20 face radiance in its stated range. It has no runtime handoff to perspective. A flat front-facing plate is a common special case that lets the two methods check one another. Arbitrary perspective still needs the projected sides.

### Scope of the evidence

The [study](../../renderer/src/unified/study.rs) samples the same 192 × 64 × 192 cells through native rock pages plus the gameplay plant provider and independently through point queries. It uses linearised native pigments or material colours, fixed diffuse lighting, and one local hard-shadow query per lit face. The box integral is of that specified signal. It excludes scenery outside this section, the full Earth shader and the cost of transporting light through a moving world. The centre camera over the meadow is 85° down at 45° yaw. The other heights reposition the eye to stay over the same patch.

The CPU polygon buffer grows if needed. The Vulkan kernel uses ten vertices and eight pending jobs per invocation. A vertex overflow, job overflow or iteration limit marks the pixel unresolved. Hardware image checks reject unresolved output. Its float arithmetic can change a rounding decision even with complete coverage. CPU and GPU never alternate as a function of distance. No universal proof of byte identity across backends is claimed.

| Eye height above the original camera's ground datum | Crop | Centre ray | 16 samples | 256 samples |
|---|---|---:|---:|---:|
| 14 m | 192² | 7.615 | 1.190 | 0.248 |
| 38 m | 96² | 17.722 | 2.502 | 0.539 |
| 74 m | 56² | 28.643 | 3.669 | 0.740 |
| 135 m | 32² | 37.423 | 5.935 | 0.990 |

Numbers are mean absolute 8-bit RGB differences between the analytic CPU result and an independent point walker at increasing spatial sample counts. The walker shares the same world and lighting rule. The convergence is evidence. A finite grid cannot certify the continuous result.

For 12 frames at 74 m rising 0.2 mm each, the mean absolute consecutive change in G − (R+B)/2 over 11 intervals was 0.01045 display codes for the CPU integral and 22.80904 for one rotating subpixel sample. This control has no temporal reconstruction. Comparing it with the whole game's adaptive mode would be misleading. The image sequences also have a much smaller field of view than the original diagnostic.

### What was rejected

* A register implementation capped at eight vertices left 52 unresolved pixel evaluations across the four initial crops. The validity flag caught this even where the final byte happened to match.
* Dividing the work across four GPU lanes per pixel reduced the median at 135 m to 4.23 ms but made the 14 m crop take 14.86 ms. The extra work hurt close views too much. No distance switch was introduced.
* Removing fully enclosed cells left the CPU answer unchanged. The GPU had 21 unresolved evaluations across four crops plus six during the rise. Even twelve vertices and sixteen jobs with duplicate endpoint suppression still left one failure in the rise. The final variant preserves the opaque interval and shares its unseen interior with the adjacent run. That change also keeps the input's occupied-versus-air pattern intact.

### Final checks and costs

[Visual study ntywx_ws](../../output/engine/eval/unified-visual-ntywx_ws/index.html) matched colour and occupancy in all 2,359,296 native cells between the bulk and scalar builders. In the four crops, all 50,240 CPU pixels kept their display values across changes to grouping, tile size, empty-space skips and thread count. An additional 75 banked and translated poses swept the old 1.6, 2 and 4.5 cell thresholds. All 19,200 paired CPU display pixels agreed there, with worst linear difference 1.73 × 10⁻¹⁵. GPU results differed from CPU on 12 of the four crops' pixels and eight sweep pixels by at most one display code. No unresolved pixels were reported in those views or the drift frames. The GPU drift metric was 0.01045. Use the raw CPU answer for reference. Switching between the floating-point implementations is not certified.

Ryzen 5 7640U, Radeon 760M, RADV Vulkan. Timings are milliseconds per **crop**. Both [final A](../../output/engine/eval/unified-perf-k0y0ejk8/study.json) and [final B](../../output/engine/eval/unified-perf-gld0yfzt/study.json) use the same packed kernel. The [initial GPU timing](../../output/engine/eval/unified-perf-7qr_ck08/study.json) predates the register ring and compact light table. Each column gives median / p95 across 30 measured translations following five warmups. The GPU measurement includes submission and a wait. It omits readback, world preparation, upload and presentation. The CPU uses six workers.

| Crop | Initial GPU | Final GPU A | Final GPU B | Final CPU A, tiles up to 16² |
|---|---:|---:|---:|---:|
| 192² at 14 m | 6.65 / 10.55 | 4.73 / 7.37 | 4.47 / 7.83 | 6.01 / 6.77 |
| 96² at 38 m | 5.27 / 8.80 | 3.92 / 7.26 | 3.67 / 6.80 | 9.09 / 10.01 |
| 56² at 74 m | 5.81 / 9.87 | 3.68 / 7.29 | 4.19 / 7.08 | 9.38 / 11.14 |
| 32² at 135 m | 8.26 / 11.94 | 5.52 / 9.64 | 4.79 / 9.17 | 9.10 / 10.54 |

GPU input fell from 15,308,452 to 1,024,228 bytes for the same patch. CPU visibility data went from 34,078,720 to 1,610,072 bytes of allocated run, palette and offset storage. These exclude the source volume, output, scratch and driver memory. Lighting and run preparation went from 124 ms to 57 ms. Cold bulk source preparation still cost 1.55–1.57 seconds in the final timings. The native page approach does not make filling all possible plant cells viable during flight.

The CPU prefix test took 27–29 ns per prebuilt box query at widths 0.25, 1.899, 16 and 103 cells on this fixture. It suggests that **reusing already resolved visibility** is worth pursuing. No comparable general perspective speed has been demonstrated.

### Decision after measurement

Keep this as an analytic reference and a test for future shortcuts. Recomputing every exact footprint in a dense meadow, even from cached lit data, is too expensive to justify replacing the game path. The 74 m crop has only 3,136 pixels. A 720p image contains 921,600. Small, synchronized dispatches cannot predict full-frame time by simple multiplication. The current numbers still provide no credible case for a frame-wide rollout.

### Follow-up experiment on reusing perspective visibility

I tested whether the boundaries themselves can be cached for motion. For a fixed lens and orientation, let the eye follow E(t) = E₀ + tΔ and let the ray vector d(u,v) be affine in pixel coordinates. Comparing the times at which a ray crosses grid planes i and j reduces, after fixing direction signs, to the sign of

    (grid_i − E_i(t)) d_j(u,v) − (grid_j − E_j(t)) d_i(u,v).

This is a line in the pixel for each t. Its coefficients vary affinely with t, including when a new surface becomes visible. A binary decision tree can represent the whole interval. For each branch the builder encloses all reachable points in a polygon and a time interval. The minimum over the polygon is concave in t, so its endpoint chord is a lower bound. The midpoint line plus the largest possible endpoint deviation bounds the spatial cut. Branches with a proven sign disappear, and equal leaves merge. The GPU interpolates the surviving **lines** and clips areas at the actual pose. The colours come from the original lit faces. No previous frame is needed.

This argument assumes exact arithmetic, an immutable volume, fixed face lighting, a downward beam entering the top of the volume and the specified translation. Floating-point margins and comparisons are empirical. A camera turn, changed lens, edit, new shadow or different path requires a new cache. There is no gameplay reuse or delayed invalidation. A failed build reports rejection for the crop. The builder limits each pixel to 8,192 visits and the crop to approximately four million cuts. A fixed GPU stack and polygon ring still need a failure flag. Enlarging the ring from ten to twelve vertices eliminated three unresolved evaluations in the first accepted runs. The original direct measurements above used ten vertices.

[Verification](../../output/engine/eval/unified-visual-09gbrr5z/index.html) covered 12 poses for each accepted path, including endpoints. All 198,144 cached CPU pixels agreed with direct CPU display values. Largest linear channel error was below 5 × 10⁻¹⁴. Three GPU pixels differed by one code. None was unresolved. The 33 cm ascent and 25 cm sideways translation at 74 m exceeded the builder's coverage or work limits. Their images were **not** validated.

The [first](../../output/engine/eval/unified-perf-od9av06p/study.json) and [repeat](../../output/engine/eval/unified-perf-lros50qk/study.json) runs use the same twelve-vertex shader for both direct and cached rendering. Pairs are run A / run B. Each GPU median uses 30 translations after five warmups, including submission and wait, without readback. Setup adds single-threaded CPU compilation, packing and buffer creation, excluding source scene preparation. MB are decimal, counting roots and cuts only.

| Height, displacement | Crop | MB | Setup ms | Direct ms | Cached ms | Frames to repay setup |
|---|---:|---:|---:|---:|---:|---:|
| 14 m, 2.2 mm up | 96² | 2.02 | 30 / 31 | 1.79 / 1.92 | 1.37 / 1.36 | 73 / 55 |
| 74 m, 2.2 mm up | 56² | 9.92 | 231 / 309 | 3.30 / 3.14 | 3.25 / 3.37 | 5574 / never |
| 74 m, 3 cm sideways | 56² | 28.08 | 540 / 573 | 3.23 / 3.14 | 4.98 / 5.16 | never / never |
| 135 m, 2.2 mm up | 32² | 9.54 | 211 / 197 | 5.62 / 5.82 | 3.17 / 3.30 | 87 / 79 |

Repayment is the ceiling of setup divided by the positive difference in unrounded medians. Small differences change sign on repeat. The 2.2 mm movement is already over after eleven 0.2 mm steps. At 74 m and 135 m, zero pixels reduced to a single leaf. Almost every footprint contains multiple visible surfaces. Tiny camera movement does little to reduce the number of cuts still needed. Even a free builder would leave a costly per-pixel integration pass. This result rules out this implementation for interactive flight on the test GPU. It leaves open efficient approximations or reuse in simpler scenes.
