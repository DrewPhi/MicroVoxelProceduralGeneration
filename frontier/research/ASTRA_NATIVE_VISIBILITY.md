# Astra study of native voxel visibility over a planet

Research proposal for MicroVoxel, 23 December 2026. This is a derivation and an experiment plan. I ran no builds, tests or benchmarks. Timings below come from the existing flight survey. Numerical examples are calculations under stated assumptions.

## Recommendation

Buy one piece of information first. For a set of exact camera rays, how many **distinct raw geology evaluations** are unavoidable in the current implementation after sharing all support, vegetation and light dependencies? A hit-only trace with a recorded dependency graph can answer this much more cheaply than building a new streamer. Count the union of dependencies for the observed algorithm. A different algorithm may need fewer.

I would compare two small experiments.

1. **Keep Earth.** Compute its existing support rule with three 64-bit passes. Request a rock bound before requesting support. Make the expensive unit a shared geological dependency, often an entire drainage catchment. Separate the price of visibility from the price of reproducing the present lighting.
2. **Try a new world version.** Move most geological work into a small number of reversible integer deformations of the native lattice. Cut genuine 3D caves through that mass using bounded local operations. Query the deformed coordinates directly and prove which ray intervals can intersect matter. This removes most up-front source construction and permits a useful theorem about work even on folded terrain.

The second experiment has the higher ceiling and the higher artistic risk. It changes seeds, terrain and physics data. Its speed must be measured against an independent exact traversal of **its own** world. An easier landscape cannot establish a renderer speedup over Earth.

The target throughout is the first occupied native cell, its material, entry face and exact ordering along the specified sample ray. Every level of a search asks about the same 6.25 cm cells. No level returns approximate geometry. The final image still needs a sampling convention. A one-cell post can genuinely alternate between hit and miss as a pixel ray moves. Exact point visibility cannot guarantee a temporally band-limited image.

## What the current cold cost buys

In [long_range.rs](../renderer/src/long_range.rs), jobs project 12,288 m square cores onto screen rectangles. Missing pages call [build](../renderer/src/bin/volume_fbm/grid.rs) on 225 × 225 × 81 controls with overlap disabled. The core has 192 horizontal intervals. Its surrounding support and lighting data raise the horizontal count by a factor of about 1.37 relative to 192². Each page has 4,100,625 control addresses. Density, slot and lighting arrays alone consume 47.12 MiB. Another 392 bytes per allocated mixed slot, climate, staging and CPU copies follow.

The [Radeon 760M flight survey](../docs/history/LONG_RANGE_FLIGHT.md#8-measurements-on-the-radeon-760m) reports 23,379 ms cold and 4,162 ms for the single subsequent 128 km descent frame, with 80 pages and 68 restores. The cold average is 292 ms per scheduled page including associated work. The raw evaluator's share needs profiling. Even a 100× reduction of that entire cold path leaves 234 ms. Retaining 80 pages at an illustrative 80 MiB each takes 6.25 GiB. Extending that scheme to a planet is unattractive before considering any ray arithmetic.

There are three different sources of work.

* [Earth rock](../world/src/earth.rs) evaluates oblique volumetric noise, warped tectonic fields, climate and nonlinear cuts at 64 m knots. [Drainage](../world/src/drainage.rs) builds a 128² table of cuts from a 68² network, since 16 interior sites per axis need 26 more on each side. A single uncached lookup can initiate that construction. Current shared and thread-local directories cap entries at 48 and 12 respectively. Making rock requests sparse in random order can amplify this cost.
* [The world sampler](../world/src/volume_fbm.rs) filters seven raw values per foundation sample, checks support down to bedrock, then applies a curvature stencil and face-local support at 16 m. Four simplex knots determine the coarse value for a single cell. Five finer octaves determine ambiguous signs. Computing all 125 quarter knots of a mixed brick is attractive only with enough reuse.
* [The shader](../renderer/src/bin/volume_fbm/trace.wgsl) materializes planting sites, a roof map and a light volume. The roof search scans down a column. Illumination can access eight neighboring directions at three distances plus four sun samples. [Highlands](../renderer/src/highlands.rs) also needs the same native habitat and edit decisions on the CPU. A primary hit does not define all of its shading dependencies.

At 100 km the flat survey reports 232,942 level-camera sea hits in as many distinct 64 m columns at 960 × 540. At 60° vertical FOV the separation of central rays is approximately distance divided by focal length. At 1080p the focal length is 935.3 px, so at 550 km adjacent central rays are about 588 m apart transversely. At 540p the separation doubles. Projecting the whole region into loaded bricks wastes the large spaces between those rays.

## The curved horizon changes the calculation

Assume an ideal spherical planet of radius R = 6,371,000 m, straight rays, eye radius ρ = R + 24,000 m, opaque interior through radius a and no material above b. These are model inputs. Atmospheric refraction, weather and the planet's actual shape are separate choices. For a ray with inward radial component μ, let

    A = sqrt(ρ² − a²)       B = sqrt(ρ² − b²)       x = ρ μ.

The squared radius at distance t is ρ² − 2xt + t². A ray with x < B misses the outer shell. Otherwise it enters at x − sqrt(x² − B²). When x ≥ A it must stop no later than x − sqrt(x² − A²). When B ≤ x < A it can cross the entire shell and leave at x + sqrt(x² − B²). In computations rationalize the near root as B² / (x + sqrt(x² − B²)) and handle tangencies conservatively.

With a = R and b = R + 3,674 m, the datum horizon is **553.52 km** away along the line of sight. The farthest potentially visible crest approaches A + sqrt(b² − a²) = **769.92 km**. A ray just clear of the datum can spend 432.79 km in the possible terrain band. The grazing interval occupies only 0.689% of a uniform inward hemisphere. It can dominate the slowest GPU lanes. Never assume that seeing the sea horizon covers every mountain.

The datum example assumes an opaque sea or land interior. For rock behind transmitting water use the radius of a proven solid floor or solve the water and rock paths separately. At a hypothetical floor 650 m below the datum the far bound becomes 795.70 km. Explicit objects outside b require their own index. If edits tunnel through the guaranteed interior, split or remove that guarantee where the edits can matter. For center-based occupancy, enlarge b and contract a by at least the cube circumradius √3 h / 2 for cell side h, in addition to any field uncertainty.

For a direction uniform in the inward hemisphere, μ is uniform on [0,1]. Define

    J(x,c) = (x sqrt(x² − c²) − c² acosh(x/c)) / 2.

Integrating the two chord cases gives a mean candidate length of

    [J(ρ,B) − J(ρ,A) + J(A,B)] / ρ.

The full grazing contribution alone is 2 J(A,B) / ρ. The table fixes a at the datum and changes the assumed maximum. These are sensitivity examples. A smaller maximum needs an actual proof.

| Outer elevation | Mean candidate length | Mean length / 64 m | Mean from grazing rays alone |
|---:|---:|---:|---:|
| 3,674 m | 12,624 m | 197.2 | 1,971 m |
| 1,024 m | 3,354 m | 52.4 | 283 m |
| 128 m | 407 m | 6.35 | 12.4 m |
| 32 m | 101 m | 1.58 | 1.55 m |

Length divided by spacing omits orientation, first cells, hierarchy overhead and early occlusion. A frame prediction requires all four. The important result is the potential leverage from **local** narrow bands.

### Coordinates and exact ordering

For a new planet I would place integer voxel centers in one Earth-centered Cartesian frame. The radius is 101,936,000 cells. Local camera origins preserve fine differences. Sea level is a squared-radius comparison. Gravity follows the local radial direction. At large distances world cube axes inevitably tilt relative to local up. A globally cubical, seam-free lattice with every column normal to the sphere is geometrically impossible. Keeping the lattice fixed requires testing slopes, feet, trees, buildings and underwater physics away from the pole. Bending only the rendered rays would change collisions and occlusion.

For a center-snapped eye and positive axis magnitudes d, the next crossing after q steps on axis i is proportional to (2qᵢ+1)/dᵢ. Omit zero components. Compare products in two unsigned words. At crossing n/dᵢ the new count on axis j is

    floor((n dⱼ + dᵢ) / (2 dᵢ)).

Advance all tied axes and choose X, then Y, then Z for a tied face. Recover the latest face from the winning cell independently of any skip. At 800 km the largest component count is 12.8 million, so its doubled numerator fits 25 bits. A Q22 direction component uses up to 23 bits. Two 32-bit words suffice for crossing products. A CPU oracle can use u128 for squared finite-range clipping. A floating guess on the GPU is safe only with exact remainder checks and a fallback when the guess misses its proven correction range.

The current paged shader has a 1.96 limit on its doubled crossing parameter, 10,000,000 sentinels in several domains and a two-iteration correction. Audit the edit traversal, water, face comparisons and page entry along with the primary walk. The 256 km cap in Highlands cannot simply be raised. Q22 rounding alone can move a normalized ideal direction's transverse position by roughly 16 cm over 770 km, even before camera arithmetic. Matching Q22 exactly is a valid compatibility target. For a new convention consider integer unnormalized pixel directions from a high-precision camera basis with at least 26 fractional bits of equivalent directional precision, then compare against a new oracle. Multiplying an already rounded f32 direction by a larger constant cannot recover lost bits.

## Preserve Earth with a cheaper exact dependency graph

### Ask for an upper bound first

Work in signed control units after removing the vertical trend. Rooting only decreases a foundation value. Let H be an upper bound on all eight signed foundation corners of a 64 m tile, before rooting. For every 16 m quarter knot in the tile, the shaped value is at most 4H because both clamps preserve that upper bound. Two detail octaves can add at most 93. The face support ceiling is at most 8 max(0,H) − 14. Subsequent erosion and the weak-knot rule can only decrease the value. Therefore

    Qmax = min(4H + 93, 8 max(0,H) − 14)
    native density ≤ 256 Qmax + 3528.

* **H ≤ 0 proves no rock anywhere in the tile.** The maximum is −56. Even a rigorous upper bound on the raw stencil suffices. Neither the entire downward support path nor sculpt's exterior second differences are needed for this rejection.
* H ≤ −43 proves absence even in the 16,384-unit shoot band. The maximum is −16,696. Outside the vertical range where shoots exist, use the first test.
* If all eight **supported** values are at least 28, the minimum quarter value is at least 4 × 28 − 96 = 16, including the ceiling. Density is at least 16 × 256 − 3776 = 320. This gives a solid tile before cuts.

Every quarter has nonnegative interpolation weights within its owning face. No local planting site can have a necessary strong positive corner in the first case. A crown rooted below the tile can still enter it. Keep the canopy, placed objects, water and cuts independent. Some shader paths use a missing brick as a semantic signal in soil or surface probes. Apply the bound to visibility first and reproduce those probes before changing any slot conventions.

The existing air certificate in [Earth](../EARTH_68.md#conservative-empty-air-bound) concerns a single raw column. A cheap safe extension for a foundation corner at y is to require saturated air at its center, all four horizontal neighbors and both vertical neighbors. For y ≥ 1, sufficient thresholds are y ≥ air_from(center) + 1 and y ≥ max air_from(horizontal neighbors), with the separate top guard handled analytically. A looser raw interval also works. Propagate upper endpoints through the positive seven-point stencil and its exact floor rounding. Do not infer an entire region from four samples of the warped province field.

For sparse queries a second option is to propagate two masks for each column, definitely core and possibly core. The forced descent makes naïve monotonicity unsafe. If a formerly blocked foot acquires a solid cell below, the algorithm is forced down that new branch and may lose its old sideways escape. A safe ternary recurrence at a core cell uses its downward result when the below cell is known core and the disjunction of side results with one fewer detour when it is known blocked. If its below state is unresolved, require both branches for a guaranteed yes and either branch for a possible yes. Evaluate side results at the same height in increasing detour budget. Resolve uncertain values on demand.

### Compute all exact support decisions in three bit passes

The forced descent in [rooted](../world/src/earth.rs) is useful. Its result for a core cell is identical throughout a contiguous vertical run of core cells. Each run delegates the decision to its lowest cell. That cell may use a horizontal neighbor with a smaller budget.

Index y = −10 through 53 by bits 0 through 63 of an unsigned word, increasing upward. At −10 the raw field is 1,920 and even the most negative legal neighbor above cannot erase this guaranteed core. The next step down is guaranteed. At y = 54 the signed foundation is at most zero. The raw cap is 192 at 53, zero at 54 and −192 at 55. The stencil cancels the vertical linear trend. At 55 the foundation is at most −192 and decreases above it. Thus y = 54 remains a possible fringe and needs an explicit top-neighbor check for support from bit 63. It can never carry a core path.

For each horizontal column let C mark foundation values at least 28. Use unsigned 64-bit wrapping shifts and addition, or two 32-bit words with carry. OR4 is over horizontal neighbors only.

    B  = C & ~(C << 1)
    F0 = 1
    R0 = C & ~(C + F0)
    F1 = 1 | (B & OR4(R0))
    R1 = C & ~(C + F1)
    F2 = 1 | (B & OR4(R1))
    R2 = C & ~(C + F2)

B marks run feet. Adding a one at a selected foot zeros every one in that run by carry propagation. The zero immediately above absorbs the carry, or the word overflows harmlessly. Every other run stays unchanged. Intersecting the complemented sum with C extracts precisely the selected runs. Induction on the number of sideways steps proves equivalence to the recursive forced descent, including reversals. Neighbor values come from the preceding pass.

For foundation v ≤ −28 keep v. For v ≥ 28 keep v only at R2. For −27 through 27 keep v if any of the six face neighbors is in R2. Failed checks become −40. Apply the analytic guard rules beyond the word. Reserve one horizontal ring for fringe, two for lateral detours and one for raw foundation neighbors. Add the sculpt ring when buying a complete brick. A 225² word array is 405,000 bytes. The expensive raw controls are still required when no interval can settle the result.

This addresses repeated support work and facilitates a compact source cache. If that work is 10% of total cold time, even free support improves total time by at most 1/0.9 ≈ 1.11×. The more important question is how many raw calls a proof can avoid.

### Keep a small exact description of mixed tiles

An alternative to a 392-byte mixed slot is the eight signed supported corners and their 24 external axial neighbors. These 32 signed 16-bit values occupy 64 bytes and determine all sculpt samples of the tile. Neighboring quarter checks stay on the smallest shared face, so they never escape this stencil. Recompute hashes and weak-knot decisions only for requested simplex vertices. The comparison excludes ecology, lookup keys, acceleration data and lighting. Keeping the actual signed control values instead of duplicate stencils can be smaller again. For a hot region use the expanded slot if measured reuse repays the cost.

Bucket demands by drainage tile, then by signed horizontal knot, then by vertical run. A body of work crossing a dependency boundary must either request the true neighbor or carry proof of irrelevance. Unknown is a pending state. Cache exact light values separately by world and sun revision. For the first experiment record the extra dependencies of roof, light, reflected shore, shoots and roots even if only primary geometry is timed.

## A new generator whose uncertainty can be bounded

### Permute native cells into geological coordinates

Take a world-space cell p in integer units. Compute coordinates q = W(p) by a short list of assignments such as

    x ← x + U(y,z)
    z ← z + V(x,y)
    y ← y − T(x,z)

Each displacement returns a signed integer number of cells. To invert, reverse the order of assignments and negate their increments. This works for arbitrary nonlinear displacement functions of the other two coordinates. The composition permutes the integer lattice. The starting mass is a ball in geological coordinates, with rock where |q|² ≤ R_cells². Use sufficiently wide arithmetic for squared coordinates and intermediate values.

An x displacement that varies with y can fold a cliff back over a valley. In a local tangent model with signed density F = T(x + U(y),z) − y, the vertical derivative of the smooth extension is Tₓ U′ − 1. It can be positive on some layers and negative on others. For example, in cell units take U(y) = 2y on [0,8], then U(y) = 32 − 2y on [8,16], zero outside. Take T(u,z) = u − 4 over this small patch. At x = 0 the cells y = 0, 8, 16 have F = −4, 4, −20 respectively, and y = −8 has F = 4. One vertical line crosses two distinct rock intervals. The bottom rock and overhang are both ordinary native cells.

Use dyadic, integer-interpolated fields for U, V, T. Start with a few octaves per assignment. Broad smooth displacements establish ranges, shorter anisotropic ones bend bedding across their shoulders. Ridge and terrace operators can be evaluated with interval arithmetic. Keep each field's global amplitude, local range and local variation bound available to the query. Choose independent seeds and integer changes of basis to reduce directional repetition. Keep unimodular changes of basis local to a conjugated shear, with their distortion included in the bounds.

The mathematical precedent is the additive coupling construction in [NICE](https://arxiv.org/abs/1410.8516) and the use of discrete invertible mappings in [Integer Discrete Flows](https://arxiv.org/abs/1905.07376). There is no learned model in this proposal. The useful property is the exact count of native cells under inverse mapping.

### Supply topology explicitly

A continuous invertible deformation of a ball cannot create a tunnel. Integer bijections preserve counts but do not preserve face adjacency. The generator must handle both facts.

* Generate branching galleries as chains of overlapping capsules in geological coordinates. Connect adjacent seed domains through deterministic shared portals. A capsule test projects a cell center onto its segment, clamps to the endpoints and compares squared distance against radius with integer cross-products. Authored portals can be required to include a face-connected sequence of native cells. Include some entrances outside the base ball to open cliffs.
* Use unions of bounded protrusions for resistant beds and stacks, and differences for vents, weathered arches and ravines. Give every operation a support box and deterministic priority. At a box where an operation vanishes, drop it. Where an operation covers the whole box, propagate its Boolean result. Keep materials and owner precedence when removing an expression branch. This follows the local simplification approach of [Keeter, 2020](https://www.mattkeeter.com/research/mpr/) and [Barbier et al., 2025](https://wbrbr.org/publications/LipschitzPruning/). [Paris et al.](https://people.cs.uct.ac.za/~Jgain/wp-content/papercite-data/pdf/paris2019.pdf) demonstrate the geological range of procedural implicit features. Their polygonization step is unnecessary here.
* Bound the cost of finding operations. Assign compact features to fixed-size seed domains grouped by maximum support radius. A query visits intersecting domains expanded by that class radius. Limit the number generated per domain and include the count in the cost. For long rivers use segments tied to common endpoint records. Any upstream erosion pass must expose its dependency radius explicitly.
* If rooted terrain is a design requirement, supply constructive supports or a separate local support test and include its dependencies. Neither inversion nor clipping away isolated rendered pixels certifies attachment. Reject the candidate if it produces implausible detached rock or trapped caves.

Climate, erosion style and biome controls can modulate the shear parameters when they depend only on the two unchanged coordinates of that assignment. A gate depending on the displaced coordinate breaks the simple inverse. Use a separate bounded 3D operation for fully local effects. A globally repeated extruded shear risks visible correspondence between distant regions. Measure correlations and inspect distinct orientations on the planet.

### Bound a box before evaluating its fine detail

For a box of possible centers, carry three integer coordinate intervals. Each shear adds its displacement interval to one coordinate. For bilinear noise wholly inside one knot patch, its extrema over a rectangle occur at the four corners. For piecewise linear interpolation split at simplex boundaries or use all incident knot extrema. For a field too fine to evaluate economically, add its entire remaining amplitude range including quantization. Never use an average as an endpoint. Evaluate the minimum and maximum squared norm of the resulting interval box by selecting each coordinate's nearest and farthest absolute value.

This gives air, solid or unknown. The first two results are proofs once additional operations and edits are accounted for. Unknown triggers a narrower interval, another octave or a split of the original world-space box. The exact cell evaluator terminates the search. To avoid repeatedly evaluating every broad octave, carry the active interpolation coefficients to the child until the transformed coordinate interval crosses a knot. Compare that cost with recomputation. Simplicial interpolation gives affine coefficients within each patch.

For a quantitative bound let δ be the diameter of the propagated coordinate box in the maximum norm, measured in metres. Suppose the continuous part of shear i has maximum-norm Lipschitz constant Lᵢ and its rounding error is at most h/2. Let eᵢ bound additional excess width from an unresolved tail or a deliberately loose interval. Then a valid propagation rule is

    δ_next ≤ (1 + Lᵢ) δ + h + eᵢ.

Implement this as an explicit cap using a sampled center and outward bounds, or bound ranges directly from the contributing knots. A center with a symmetric radius must use the actual maximum distance to the endpoints and include rounding. The inequality is a requirement on the returned widths. A crude interval evaluator need not achieve it. With a fixed number of bounded shears, side s ≥ h and eᵢ = O(s), the final diameter is O(s). Products of large slope constants can destroy practical utility. Record actual interval widths, including worst fold locations.

### Why this can scale to a horizon

Here is a work bound that accommodates vertical cliffs and folded layers. Use metres in the following argument. At one search size s let E be the union of all cubes of side s for which the base rock query returns unknown, expanded by s/2 in the maximum norm. Use a disjoint aligned grid before expansion. Let N be the count of those original cubes crossed by a ray. Assume the origin is outside their expanded set.

Every intersected cube contributes at least a length s of ray in its expansion. Almost everywhere at most eight expanded cubes overlap. Consequently

    N ≤ (8/s) ∫ 1_E(o + t d) dt.

This holds for almost every direction, including arbitrarily short grazes of the original cubes. For rays confined to grid boundaries use a larger multiplicity bound of 27. For directions uniform over the inward hemisphere, the spherical volume element about eye o yields

    E[N] ≤ 8/(2πs) ∫_E |p − o|⁻² dV(p).

The integral is the right quantity to minimize. It weights unresolved volume by inverse squared distance. It counts every possible crossing even behind an opaque nearer ridge. Occlusion only helps.

Extend W to continuous points by translating each half-open native cube by the displacement of its center. Because W permutes centers, this extension preserves volume exactly. Suppose its maximum displacement is D. An unknown cube maps into a shell about the ball boundary because its interval norm straddles R. Bound the image of the **expanded** cube with the same interval arithmetic and add the native half diagonal for cube interiors. If every resulting image fits R − η ≤ |q| ≤ R + η, define b′ = R + η. The diameter bound above gives η = O(s) for the base shape under its stated assumptions.

For b′ + D < ρ, the triangle inequality gives

    |p − o| ≥ |q − o| − D ≥ (1 − D/(ρ − b′)) |q − o|.

Changing variables to q and integrating over the entire shell provides the following bound. Put γ = 1 − D/(ρ − b′).

    E[N] ≤ (8/γ²) (2η/s) (b′/ρ) log((ρ + b′)/(ρ − b′)).

To see the last step, integrate over spherical angles about the planet at fixed radius r. The integral of r² / |q − o|² over solid angle is 2π (r/ρ) log((ρ+r)/(ρ−r)), increasing for 0 < r < ρ. Multiply its upper endpoint by shell thickness 2η.

For a fixed, suitably elevated eye, bounded η/s and bounded γ away from zero, this gives **constant expected unknown cubes per size**. A traversal tests at most eight children per expanded parent. With a constant number of initial roots and dyadic sizes this gives expected O(log(S/h)) cube tests per ray from side S to h. Handle the few coarse sizes that violate b′ + D < ρ separately. The theorem counts cube tests. Evaluating all earlier octaves on every test can add another logarithm. A fixed bounded density of ray directions relative to the hemisphere multiplies the expectation by that density bound.

The theorem does not cover deterministic pixel rows aimed exactly along a ridge, a ground camera inside the shell, or an unlimited number of caves, edits or trees. For another family of features add its own inverse-distance integral over unresolved neighborhoods. A capsule of radius r and length l has volume πr²l + 4πr³/3. Subtract the volume with radius max(0,r−ε) from the one with radius r+ε to bound its boundary neighborhood of thickness ε. Divide by a proven squared minimum eye distance and sum. This exposes the extra cost of many fine galleries. An unbounded population can invalidate the estimate.

The coefficient is conservative. At 24 km with small η and D = 4 km, 8 log((ρ+R)/(ρ−R)) / γ² is about 72, before multiplying by 2η/s and child fanout. A bound of this size leaves the achievable frame time open. Tighter local tests and front-to-back termination remain essential.

## How to render either source

Use one ordered ray query with several interchangeable ways to answer it. Each result carries a world version, a domain of proven native cells and any edit, planting, sun or time versions it depends on. Independent sources can propose an upper bound by returning a real occupied cell on the ray. An earlier unresolved interval still has to be settled.

1. Intersect separate envelopes for the planet, dynamic water, possible vegetation, placed blocks and vehicles. Advance over proven sky. Use outward-enclosed root calculations. A nearly tangent ray with uncertain discriminant must be retained.
2. For coherent rays, begin with a small screen rectangle and a common depth interval. Bound **all** possible native centers intersected by that beam. Transform the bound through the source. Reject proven air. If fully solid, intersect each member with the domain and test ownership at the first cell. Keep successful results as per-ray candidates.
3. When the bundle spreads, use a dual traversal of screen rectangles and world boxes. For each world box, project its conservative envelope into a screen rectangle, then intersect the actual discrete pixel rays. Record a bit mask of surviving pixels. A world box whose projection contains no sample needs no child geometry. A box covering a pixel but missing its exact ray cannot contribute. At the near plane use conservative clipping or retain the whole parent mask.
4. Choose the next split by estimated work. Split the screen rectangle when the bundle buys many irrelevant world boxes. Split the world box when many rays share one expensive unresolved expression. Switch to private traversal when few lanes remain. Cache only reusable proof data. For a one-pixel query evaluate a procedural field in registers when possible. This extends the existing [beam and ray analysis](../docs/history/EXACT_FBM_VISIBILITY.md) and the beam idea in [Laine and Karras](https://research.nvidia.com/sites/default/files/pubs/2010-02_Efficient-Sparse-Voxel/laine2010tr1_paper.pdf).
5. Group expensive missing work by source dependency. Put slow grazing rays in a continuation queue carrying the original direction and exact integer crossing counts. Near work may provide early bounds. Never discard candidates by a shared minimum across a packet. A box is hidden only for lanes with a proven earlier winner. For global reduction, the sum of the three nonnegative crossing counts is strictly increasing along one ray even at simultaneous crossings. Resolve equal keys using the canonical material precedence for that cell. Use a second pass to fetch the winning record if an atomic key cannot carry the whole result.
6. After geometry, schedule the actual material, shadow, atmosphere and reflection dependencies. An exact primary hit does not imply exact transmittance through water or exact secondary visibility. Keep them separate in timing and validation. If capacity runs out, drain a smaller wave and resume, or use an exact direct query.

This is an inverse lookup of which world expressions can affect the fixed pixel samples. It requires no terrain triangles or intermediate approximation of the rock surface. As an alternative for moderate ranges, direct per-ray traversal is simpler and likely better whenever synchronization costs dominate. Compare the two at identical sample rays.

### Motion and edits

Retain certified empty boxes and local expressions across camera motion. A previous result can suggest a likely upper bound. Validate that the new ray actually enters an occupied native cell and that all earlier space is clear. Moving 32 m per frame is 512 cells. Even at great distance, reusing a previous hit identity is unsafe. For a packet with an empty depth interval, store a slight spatial enlargement only if the enlarged interval was itself proved empty. Small changes of origin and direction can then reuse the interval by containment.

Overlay persistent edit records on immutable geology. For additions query an independent sparse spatial index. For a removed winner resume after its cut interval, or after one cell if no larger cut can be proved. Include water overrides and vegetation invalidation when their roots or supports change. Large repeated structures are candidates for a compressed voxel DAG. [GPU editing of compact voxel representations](https://diglib.eg.org/items/ffd7acf6-01f7-4e53-87f8-4cded382c944) and [transform-aware DAGs](https://pure.tudelft.nl/ws/portalfiles/portal/245990567/3728301.pdf) are relevant for authored content and plant atlases. A DAG cannot remove the initial expense of discovering unrelated procedural leaves.

Plant queries must expand each ray interval by maximum root-to-tip displacement in every permitted direction before selecting possible sites. Cheap climate, occupancy and canopy bounds can reject a site. For the remainder, evaluate the exact rooted model and its native transformed voxel atlas. A new global planet needs a convention for radial growth and gravity. Inverse sampling a rotated tree into fixed world cells must be specified identically in collision and rendering. A locally vertical tree in a tangent frame cannot be assumed to live on the world Y axis.

For the ocean, intersect a conservative shell of possible swell and wakes. Clip work further using local crest and trough bounds. At candidate cells compare center radius to the deterministic quantized wave level with wet and dry edits. A grazing wave can occlude the distant shore. A visual sphere through the datum cannot replace this classification. Key dynamic bounds by simulation time. Preserve a second rock or vegetation result where water transmits.

### What information costs

For an arbitrary editable segment of m independent binary cells, consider a ray that finds only air. If one cell was neither queried nor covered by a valid summary, toggling it produces an indistinguishable input with a different answer. The worst case needs m point queries in that model. For an arbitrary region of M such cells, any representation supporting exact singleton queries for every possible arrangement needs at least M bits in the worst case by counting the 2ᴹ possible arrangements. A signed edit index or a compact seed changes the information supplied to the algorithm. A 32-bit seed defines at most 2³² possible base worlds for a fixed recipe. It gives no lower bound of one bit per generated voxel. Evaluation time and persistent edits become the issue instead.

| Alternative | Cost model or worked size | Decisive failure case |
|---|---|---|
| Native occupancy bit grid | 1 km³ at 16 cells/m contains 4.096 trillion cells, 512 GB for one bit per cell | Materializing pristine volume consumes the budget immediately |
| Dense Earth pages | 47.12 MiB fixed arrays plus mixed slots per page, 80 pages in the 128 km survey | Cold geology and restore churn |
| Lazy Earth | 64 bytes of shared controls per isolated mixed rock tile before indices or ecology, plus dependency generation | Isolated probes repeatedly trigger drainage and rooted columns |
| Direct bounded deformation | No prebuilt columns, expected logarithmic cube tests under the hypotheses above | Excessive octaves, large interval inflation, artistic or connectivity failure |
| Continuous sphere or polynomial intersection | Potentially cheap proposal for the location of an occupied cell | A ray through a cube corner may hit rock while the continuous field stays negative all along the ray |
| Visibility packets | One expensive box query can serve many lanes, with mask and queue overhead | Grazing, foliage or thin geometry creates divergent single-lane work |

In particular, a directional field bound can accelerate native traversal, as suggested by [Generalized Lipschitz Tracing](https://onlinelibrary.wiley.com/doi/10.1111/cgf.15202). It must enclose the displaced cell centers and any interpolation or quantization error. An approximate fitted derivative has no authority to reject geometry.

For a bandwidth sanity check, a million active rays traversing 19 sizes with three 16-byte records per size consume 912 MB per frame if every record reaches memory once. At 60 Hz that is 54.7 GB/s before writebacks, shading or contention. It favors carrying small expressions in registers and sharing only large dependencies. Likewise, three shears with four bilinear octaves each require up to 48 corner evaluations for one complete point query without reuse. Repeating that at every size would be 912 million corner evaluations per million rays. A convincing experiment must show how many disappear through incremental reuse and early exits.

## Smallest experiments that could change the decision

### A. Existing Earth, independent of frame scheduling

1. Implement just the support mask calculation on signed foundation columns. Exhaust short columns and narrow neighborhoods against a slow forced-descent oracle. Include a failed lateral escape after inserting a new core below, an isolated summit at bit 63, a y = 54 fringe, detours that reverse direction, ambiguous neighbors, negative tile coordinates and a boundary crossing. Then compare real signed output arrays for complete pages with adequate halos. Any mismatch rejects the change.
2. Count upper-bound rejections before support. Split results by shoot band and by crossing crown. Compare the 32-control lazy evaluator with full quarter expansion at 1, 4, 16 and 64 queries per tile. Count distinct controls, raw samples, drainage tiles, canopy sites and bytes, including neighboring work. Preserve exact material probes.
3. Replay a sparse, stratified set of camera samples at the existing 6, 64, 128 and 256 km flat ranges. Include a full horizon row and off-axis corners. Build the union of raw requests for visibility only, then add habitat, roof, light, reflected shore and edits separately. If ideal sharing still requires most of the scheduled raw controls, stop expanding the sparse streamer until the regional test or generator improves.

### B. New planet, with no page cache

1. Start with a ball, three integer assignments, two shears capable of forming a fold and a single gallery through it. Pick one low-relief and one high-slope setup. Use the same integer predicate in a slow walking oracle and an independent interval walker. Include a translated local fixture where every native cell can be inspected. Prove the interval contains the actual minimum and maximum by exhaustive enumeration on small boxes. Test inverse identity at negative coordinates, extrema and arithmetic carry boundaries.
2. At planetary radius construct rays immediately above, on and below each tangency. Include crests beyond 553 km, an isolated one-cell tower, an edited underground passage, tied two-axis and three-axis crossings and a zero direction component. Use the analytic shell to narrow the **oracle's** labor only where that shell is independently proved. At selected crossing events enumerate surrounding cells using rational arithmetic. Audit both primary and transmitted paths.
3. Log unknown boxes by size, transformed interval diameter divided by size, paid hashes, actual first-hit distance, feature count, lane utilization and queue bytes. Compare isolated rays, shared initial bounds and dual traversal. If the median uncertainty grows rapidly as s decreases, investigate correlation-preserving affine bounds or a cheaper field before attempting a production shader.
4. Add the same explicit edits, full-density vegetation, weather and ocean to both implementations of this world. Compare with the current Earth's mountain, coast, cave and forest references on their artistic merits. Inspect slope distributions, overhang thicknesses, isolated mass, reachability and repeated features as well as images. A version with missing plant, shadow or physics work cannot establish a speedup.

### C. Acceptance

For each candidate require zero differences in canonical cell, face, hit type, owner, material and crossing order against its matching oracle. Also compare collision sweeps, native placement, digging and negative-coordinate queries. Use the [primary player-height comparison](../docs/history/PRIMARY_VISUAL_CHECK.md), dawn and night views, clear skies, cave exits, banked flight, teleport, fast reversal, submerged views and time-varying waves. Preserve separate cold, warm and continuously moving results. Run timed jobs serially. Report visible work, total work, peak resident and pending bytes, CPU/GPU time and p50/p95/p99 frame intervals at matched resolutions. For 1080p at 60 Hz the whole frame has 16.67 ms. A 540p hit-only pass cannot establish that target.

The decision is empirical. Keep Earth if sparse exact queries and measured reuse make its dependencies affordable. Advance the reversible generator if it can reproduce the required geological variety and its paid local work stays bounded on the difficult views. If grazing dominates both, invest first in tighter directional bounds and ray scheduling. If light or drainage dominates, accelerating cell traversal alone cannot solve the bottleneck.
