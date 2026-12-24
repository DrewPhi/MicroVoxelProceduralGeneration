# Exact Earth controls on demand

Research design for the existing seeded Earth. This study uses the source with 56 top intervals, a 9,984-unit shoot band and the 128 × 128 drainage cut cache. The counts are analytical estimates and worked examples. I ran no builds, tests or benchmarks.

## The proposed change

Replace the mandatory page build with a small set of typed queries. An unresolved ray interval asks for the weakest fact that can settle it. A request for a supported corner may need an exact integer value at the top and only a string of yes or no answers on the way to bedrock. A request for drainage at one horizontal knot can be answered by gathering the reaches capable of touching it and tracing their contributing streams upstream. Light and habitat queries have their own stopping conditions.

I would first prototype **inverse drainage together with thresholded support** on the CPU. Both retain the current arithmetic, seed and terrain. They change which portions of the calculation execute. A generic sparse array around the current sampler would still run an entire catchment raster on the first miss and request exact seven-point averages down every new support path.

The [current grid build](../renderer/src/bin/volume_fbm/grid.rs) reserves 4,100,625 control slots before knowing how many matter. The [flight survey](../LONG_RANGE_FLIGHT.md) establishes costly cold pages. It does not attribute that entire cost to any one function. The experiment should count and time raw geology, drainage, rooting, climate, vegetation, lights and scheduling separately. The goal is to eliminate unnecessary work even on a cold view. Spatial caching is a further benefit.

## 1. Query contracts

Use signed global coordinates and Euclidean division at every scale. A control is 64 m, a quarter knot 16 m and a cell 1/16 m. Keep the 90 m datum adjustment where the present world applies it. Record seed, generator flags and version in each immutable namespace.

| Query | Minimum result | Possible dependencies |
|---|---|---|
| Raw(q) | Exact signed control or a proved interval | Guard, regional air test, rock, horizontal Cut |
| Foundation(q, test) | Exact value, sign, upper bound or core flag | Up to seven raw controls |
| Path(q, s) | Can the forced descent attach with s lateral steps left? | Core flags below and at blocked feet |
| Supported(q, test) | Exact signed value or requested comparison | Foundation and optionally Path |
| TileClass(tile) | The class the dense renderer would assign | Eight supported controls, lower crown test |
| Quarter(q) | Final signed quarter integer | Sculpt, joint erosion, raw quarter neighbors on the owning face |
| Site(c,k) | Exact root code or absence | Quarter endpoints, climate, roof predicate, native density |
| Sky(col,h), Light(q,sun) | Skylight or packed illumination | Supported probes, roof sign, source sunlight |
| Cut(x,z,fields) | Requested fields of the reference drainage record | Nearby reach geometry, donor graph, thermal terms |

Keep **proof strength** distinct from **residency**. A result that a control is at least 28 answers a support query. It cannot provide the weight in a later interpolation. A missing mixed brick cannot be treated as a uniform brick. Carry a validity bitmap or an interval for each cached result. Stronger requests upgrade the same dependency. Use dense arrays of small local runs or signed coordinate keys with full tags. A hash collision is a cache miss.

Keep static geology independent of native placement, digging, sun and animation. Cache a cut-aware shoot, surviving crown or wet override with the required edit version. Cache packed light and shadow data with the relevant sun state. Bind dynamic water to its simulation version. A camera epoch cancels demand without invalidating a completed immutable result.

### Scheduling sketch

    request(key, required_fact, continuation)
        if cache[key] implies required_fact
            resume continuation with that fact
        else
            join the demand for key and register continuation
            schedule missing producers once

    process(frontier)
        group raw and climate demands by canonical drainage owner
        group support tests by signed horizontal column
        resolve cheap guards and interval comparisons first
        execute ready dependency batches in canonical arithmetic order
        resume consumers that now have enough information
        suspend the rest with their original traversal cursor and versions

    trace(pixel)
        for each eligible interval in exact event order
            intersect independent addition, wet and vegetation bounds
            try a terrain upper proof before asking for support
            if unresolved, request the required local controls and continue
            resolve rock, plants, cuts and water in canonical ownership order
            stop only when every earlier candidate has been settled
        enqueue actual shading dependencies of the winner and transmitted paths

A practical implementation can use a synchronous memoizing CPU evaluator for each geographic work group. This avoids a task allocation per addition or control. Coalesce GPU misses between passes by key. A resumed ray carries its original sample direction, exact event and world versions. A batch can drain under memory pressure and continue with smaller waves. The original 225² × 81 allocation is unnecessary on this path.

The separation of a requested result from the computations that supply it follows the general idea of [Adapton's demanded computation graph](https://matthewhammer.org/adapton/). [GigaVoxels](https://www-sop.inria.fr/reves/Basilic/2009/CNLE09/) also uses ray feedback to drive data production. Here every unresolved dependency must finish or be ruled out by proof before publication. There is no substitute geometry.

## 2. Sparse exact support and smoothing

### Work in signed control units

In [volume_fbm.rs](../world/src/volume_fbm.rs) the trend is 192 per vertical control. Define c(q) = recipe.raw(q) − 192 q.y. The linear trend commutes with the foundation stencil because the six axial neighbors average to the central coordinate, and the coefficient total is 22. The exact signed foundation is

    S = 16 c(q) + sum of c at the six face neighbors
    F = floor((S + 11) / 22).

Negative values require floor division. In particular F ≥ k iff S ≥ 22k − 11. For k = 28 the integer threshold is 605. During a core search at y from −9 through 53 every neighboring signed raw value is at least −576, including adjacent guard layers. Therefore

    c(q) ≥ 254  implies  S ≥ 16 × 254 − 6 × 576 = 608 ≥ 605.

**One exact raw value often suffices to certify a deep core.** A centered raw value of 253 alone is inconclusive. No neighboring raw computation is needed in the first case unless another consumer requests it. A path through a cave roof cannot jump across an unknown layer.

    raw_interval(q)
        y ≤ −10      return [−192y, −192y]
        y ≥ 56       return [192(54−y), 192(54−y)]
        if the existing saturation branch is proved, return [−576, −576]
        otherwise    return [−576, min(8096, 192(54−y))]

    foundation_at_least(q, k)
        start with the intervals above, tightened by cached exact values
        compute lower and upper weighted totals L,U
        while L < 22k−11 ≤ U
            resolve one nonconstant term, normally the center first
            prefer an already cached Cut and large weighted uncertainty
            update L,U
        return L ≥ 22k−11

An exact foundation request can stop when floor((L+11)/22) equals floor((U+11)/22). The ordinary average then has only one possible integer value. For the raw calculation itself preserve the original f64 order and branch points in [earth.rs](../world/src/earth.rs). Reuse a prior air certificate only when it actually proves the saturated branch. Guard y = 56 has a distinct value.

### Forced descent

    attached(q, s)
        if q.y ≤ −10 return true
        if not foundation_at_least(q,28) return false
        if foundation_at_least(q−Y,28) return attached(q−Y,s)
        if s = 0 return false
        return any attached(q+e,s−1) for e in ±X, ±Z

    supported_exact(q)
        F = exact_foundation(q)
        if q.y ≤ −11 or F ≤ −28 return F
        if F ≥ 28 use attached(q,2)
        otherwise use any attached(n,2) for the six face neighbors n
        return F when attached, otherwise −40

The shortcut at −10 is safe. Its signed raw value is 1,920, the horizontal neighbors equal it, and the worst raw neighbor above is −576. The next lower control is guaranteed core. A retained core run shares its result for the same remaining budget. Memoize the run and the first failure below. The exact bit-parallel three-pass variant in [the native visibility study](ASTRA_NATIVE_VISIBILITY.md#compute-all-exact-support-decisions-in-three-bit-passes) is a good promotion target for densely requested columns. Unknown bits must stay unknown.

Do not widen the allowed path. The current rule descends whenever possible. An extra core directly below a former stop can destroy a lateral escape. Treating all unknown cores as present and running the path search does not yield a safe upper bound. Query the blocking condition or carry both conditional branches. The fringe never transmits a core path. Player cuts are applied later and do not rerun geological rooting.

For a supported sign test, F < 0 immediately proves a negative result. For F ≥ 0 check attachment, since an unsupported value becomes −40. For a retained or discarded value, supported ≤ F. A negative fringe such as −12 might become −40, so its exact value still requires the attachment test. When comparing against a threshold propagate the two possible outcomes and only run the path search if they disagree.

### Optional early exit before drainage for deep mountain paths

There is a second, narrower core test. Consider an Earth rock evaluation that has already passed its air test. Take the actual finite relief immediately before the littoral and drainage-dependent adjustments. If **relief ≥ 1,600 m**, the coastal and littoral terms vanish. Scour can remove at most 57 m from relief, so meters ≥ relief − 147. The upper terrain gates now exclude lowlands, outcrop dissolution, dunes and the basalt shelf. Volcanic collapse has zero strength because meters + 90 ≥ 1,543 m exceeds its 1,540 m cutoff. All later low-elevation features remain inactive even after maximum drainage erosion.

Drainage erosion removes at most 320 + 430 = 750 m. Its multiplier is at most one because the tidal term itself contains (1−youth), and deposition is nonnegative. Thus after erosion meters ≥ relief − 897. If additionally relief − 897 − 64y ≥ 143 m, the pre-karst signed density is at least 428 after allowing rounding since gain ≥ 1. Fault removal costs at most 690 before the 0.23 blend. The gallery branch can lower the pre-blend signed value to −310 before blending, but no lower through that operation. For signed input d ≥ 428 a lower bound on the blended value is d − 0.23 max(690,d+310), exceeding 258. The upper cap at 192(54−y) must also remain at least 254, so restrict this shortcut to y ≤ 52. Round bounds outward and retain explicit slack in code.

This proves only that the raw center exceeds the 254 needed for a core witness. It supplies neither the exact raw value nor a general terrain floor. Use only if the downstream code maintains the stated gates and the normalized drainage fields stay in [0,1]. A demand for the exact value should resume from the stored intermediate or restart the canonical evaluator.

## 3. Invert the drainage raster

[drainage.rs](../world/src/drainage.rs) currently creates 4,624 jittered nodes, accumulates flow and paints influences into 16,384 Cut records. The output alone is 393,216 bytes at six f32 values per control. The inverse algorithm first identifies all reaches able to paint the requested controls. It then finds only the sources that can feed those reaches. All numerical operations at surviving dependencies follow the original order.

### Keep the original boundaries

For each requested integer control q = (x,z), the canonical owner origin is (x & −128, z & −128). Work in that owner's original 68² network with site indices 0 through 67. A global site g has nominal position 8g, and local index g − owner/8 + 26. Respect the source's rings exactly. The wind correction applies only at indices 4 through 63, breach proposals at 2 through 65 and receiver selection at 1 through 66 on both axes. Border receivers initially point to themselves.

The initial jitter and province samples are global. The late graph stages may depend on the canonical finite window. Key late stages by owner until sufficient boundary independence has been proved per stage. This prevents a sparse task at a negative origin from using a more generously padded graph than its dense reference.

### Bound which reaches matter

The jitter magnitude per component is at most J = 127.5/52 < 2.453 controls. A reach goes from nominal site g to itself or a neighbor. The current loop paints only from floor(min endpoint) − 16 through ceil(max endpoint) + 16 inclusive. If q receives any influence from g,

    |q − 8g|∞ < 17 + 8 + J < 27.453.

The differences are integers. Test **|q − 8g|∞ ≤ 27**. This leaves at most seven starts per axis, hence 49 before route formation. Use Euclidean ceilings and floors when generating the ranges. Once the receiver is known, enforce the exact integer painting bounds as well as the original rejection checks.

For a stronger test let d₀ be distance to the unbent segment at the same clamped parameter as the source. The bend offset magnitude is bounded by

    arc (5 + 12 × 1.61 × arc) ≤ 2.4575

because arc ≤ 1/4, both tangent terms clamp to ±5, |bend| ≤ 1.61 and segment length divided by the clamped denominator is at most one. A source contributes only if its bent distance is below 14. A proven d₀ ≥ 16.46 safely rejects it, with slack for the actual f64 arithmetic on ordinary coordinates. Use a certified lower endpoint or keep the candidate. A self-receiver has zero offset and must still be considered. A large terminal basin can paint a meaningful patch.

### Lazily construct the receiver graph

    survey(g)
        generate the canonical jittered XZ point
        sample province at foot and crown, bands at the reference height
        return original elevation, unadjusted rain and snow

    weathered(g)
        take precipitation correction from survey heights at the wind offsets
        independently compute the reference alluvial level adjustment
        return adjusted rain and snow plus pre-breach level

    proposal(g)
        if g is outside the allowed ring, return none
        apply the exact sink test to weathered levels
        examine neighbors and their neighbors in the original nested order
        preserve strict comparisons, rain threshold and chosen saddle
        return chosen recipient and proposed lowered level, or none

    breached(g)
        start at weathered(g).level
        reduce matching proposals of the eight neighbors by minimum
        return the simultaneous final level

    next(g)
        retain g for sinks, border or nonpositive level
        otherwise compare grades against all eight breached neighbors
        use the same distances and strict greater-than tie rule

Each stage is memoized. Proposal reads the pre-breach levels only. Applying a lowered height to another proposal changes the seed. One next query can require survey positions up to six sites away. The furthest chain is receiver neighbor, proposing neighbor and four upwind offsets. Breach's two-step lookahead fits inside that radius. Compute weather lazily so that a request for only an alluvial level does not force wind lookups.

### Gather donors, then replay the original sum

Let A be the union of all surviving reach starts for the batch in one canonical owner. For each k in A, identify immediate donors i whose next(i) equals k and i differs from k. The strongest donor determines the starting tangent. Comparing donors needs their own full flow sums. Hence the extra upstream ring.

    T = A union all immediate donors of A
    dist[t] = 0 for t in T
    queue = all T
    while queue nonempty
        take g in increasing dist order
        if dist[g] = 16 continue
        for i in the eight in-window neighbors of g
            if i is unseen and next(i) = g
                dist[i] = dist[g] + 1
                append i to queue

    clear flow, snow and sediment for T
    for each visited source i in increasing original row-major index
        g = i
        carried = 0
        for step = 0 through 16 inclusive
            if g is outside the visited set, stop
            b = next(g)
            drop = max(0, breached(g) − breached(b))
            capacity = canonical ramp from 0 to 115 at drop
            settled = carried × 0.45 × (1 − capacity)
            if g in T
                flow[g] += weathered(i).rain
                snow[g] += weathered(i).snow
                sediment[g] += settled
            carried += weathered(i).rain × (0.05 + capacity) − settled
            if b = g stop
            g = b

    for k in A in original row-major order
        choose its strongest incoming donor by flow with the original tie order
        evaluate the same tangents, including next(next(k))
        for every requested q that survived k's geometric tests
            run the original bent distance and channel formulas
            update the requested Cut fields at their original f32 cast points
    run thermal and spring logic at requested q using final wetness

The source expression for carried adds a parenthesized increment. Preserve that evaluation order and the reference ramp, square root and powers. Initial Cut has ceiling 1e6 and all other fields zero. Preserve the thresholds flow < 1.6 and level < −80. A donor too weak to paint can still determine a tangent or contribute sediment.

**Proof of completeness.** Every source that changes a requested accumulator reaches some target in T within 16 successor steps. Reversing that exact path discovers it in the breadth-first search. Every intermediate node through the target is also visited. If a forward replay leaves the visited set, reaching any target within its remaining budget would contradict the reverse search. A path can feed several requested targets. Continue through all of them. Self-receivers contribute once and then stop. An immediate donor can receive contributions from 16 more steps upstream, so the maximum distance from A is 17. Strictly falling non-self edges prevent cycles.

**Proof of arithmetic equivalence.** For each target the replay visits exactly its contributing sources in the original row-major order. Carried sediment is initialized per source and advanced over every edge before reaching that target. Thus the ordered addition stream into every requested accumulator is identical. Reordering branches of a reduction or using floating atomic adds would jeopardize this property. [ReproBLAS](https://bebop.cs.berkeley.edu/reproblas/) explains why the order can matter. Replacing the arithmetic by another reproducible sum would still need comparison with this particular historical order.

After many queries, promote the owner to a fully evaluated graph if that is cheaper. Keep the same graph and compute point cuts directly until rasterization becomes competitive. A dense 68² graph with sparse point cuts is a meaningful intermediate baseline. If promoted again, build just this drainage raster. None of these choices requires a 3D control page.

### Specialize by requested field

* Basalt uses only plume and rift. A failed thermal test gives zero spring before any wet lookup. A successful spring computation requires the final wet value.
* A climate knot needs moisture only. The channel width is at most 0.32 + 0.52 + 0.42 + 0.72 + 1.55 + 1.08 = 4.61. The wet contribution is zero at bent distance at least 12. The unbent exclusion can therefore use 14.46 for wet-only requests. Such requests still need snow where it affects width.
* For general rock preserve all six fields. The hydrological cut uses ceiling, fill, glacier and wet through erosion. The static landscape material slab retains only basalt, spring, glacier and wet in RGBA8. Reconstructing rock from those four channels would lose both inputs and precision.

## 4. Turn exact controls into sparse native queries

### Prove easy tiles, preserve the reference slot class

Let H bound all eight signed foundation corners of a tile. Rooting can only decrease them. For any quarter knot the shaped signed value is at most 4H. Positive relief adds at most 93. The support cap is at most 8 max(0,H) − 14. The remaining five octaves contribute at most 3,528. Consequently

    density ≤ 256 min(4H + 93, 8 max(0,H) − 14) + 3528.

H ≤ 0 proves absence of rock. H ≤ −37 gives at most −10,552, excluding the current shoot band of 9,984. Conversely all eight **supported** corners ≥ 28 imply a minimum density of 16 × 256 − 3,776 = 320. A tile proved clear of its own rock may contain a tree rooted below, a placed block or water. Apply independent ownership tests.

Keep the dense grid's logical mixed classification. In this source the two flags per corner test 1024 c > −28,352 − 9,984 and 1024 c ≤ 28,352 for signed supported c. OR both flags across the tile. Both set means it would have a mixed slot. A stronger rock-only proof may skip traversal without changing this logical class. The shader uses slot existence in surfaceSlope, soilColumn, shoreGap, site masks and canopy handling. For a missing logical slot, follow the same uniform fallback. For an absent resident copy of a logical mixed slot, ask the producer.

### Evaluate requested quarter knots

The eight supported corners plus their external axial neighbors give at most 32 unique signed values for all 125 quarter knots of a tile. An interior query can require this entire 64-byte signed stencil. A face, edge or vertex may use fewer. A sparse evaluator can keep a shared global control dictionary or materialize the little stencil for a group of rays.

    raw_quarter(q)
        use the exact nonzero weights of sculpt at q
        gather signed corners and their axial neighbors for curvature and exposure
        preserve rounding, two clamps, support ceiling and oriented erosion
        return the unfiltered value and its shaped base

    quarter(q)
        get raw_quarter(q)
        if signed value lies outside [−13,14], keep it
        for axes where q mod 4 differs from zero
            if either adjacent raw quarter on that axis exceeds 14, keep it
        otherwise apply the canonical weak-knot demotion

The neighbor lookup reads **unfiltered** values. Recursively calling the final quarter rule introduces spurious cycles. Axes lying on a 64 m boundary cannot cross that face. This proves the 32-control closure for all quarters in a tile. Four quarter values suffice for the affine density at one cell, eight for the existing box classifier. Preserve the sorted-axis tie rule for gradients. The five fine octaves are immutable integer hash evaluations and can stop as soon as their signed residual interval resolves the requested comparison.

## 5. Close the vegetation, material and lighting dependencies

The relevant consumers are in [trace.wgsl](../renderer/src/bin/volume_fbm/trace.wgsl), [habitat.rs](../renderer/src/bin/volume_fbm/habitat.rs) and [climate.rs](../renderer/src/bin/volume_fbm/climate.rs). For initial parity keep the shader's float comparisons, packing and arithmetic on the same backend wherever possible. A CPU terrain hit alone does not establish RGB or plant parity.

### Climate and site occupancy

* Weather is bilinear over four 512 m lattice values. At each lattice point call the same Earth climate recipe with arguments equal to eight times the integer climate indices. That function reads local province, four upwind province probes, heat, moisture, coast and the wet field at the original knot. Round each channel to 16 bits exactly as the current packer does. Shoot climate uses the high bytes and its own integer interpolation. Material deposits separately use four 64 m RGBA8 process records.
* For a cell position p, ask about the 8 × 16 × 8 m site containing it and the corresponding site one 16 m layer below. Check the current planting range, fixed XZ hash, orientation and possible root offsets. The highest legal root and the highest crown are distinct. Read eight quarter endpoints for the enclosing 16 m cube and preserve the current floor or ceiling bracket, slope rejection, climate thresholds, version-specific model rules and special submerged cases. A support proof of terrain air alone does not reject an overhanging crown.
* Upright habitat performs a roof test. Starting at the exact first control plane in habitat, check the four-corner weighted score in increasing y. An interval with upper score ≤ −18 × 65,536 is clear. Stop at the **first** score above that threshold and apply the additional strict 48 × 65,536 test there. Using the highest roof, or a binary search assuming one surface, can change the selected family. The upper tail may be skipped if all relevant signed controls are known to stay ≤ −18.
* The root lift search is a deterministic sequence of at most seven bracket refinements. Preserve the original midpoint rule even in a nonmonotone column. Use the actual final native density where its tail is unresolved. Evaluate the resulting rotated or reflected plant using the same atlas, occupancy masks, edited top and point overrides. The shadow test can visit up to nine sites with a 448-cell reach. Reuse site and atlas facts across primary and shadow demand.
* For shoots preserve the density band, activation range, climate and seed tests, and the 18-cell soil walk. The existing derivative shortcut uses the minimum of the four signed vertical quarter slopes and the fine bound 123. Any relevant cut can force explicit checks. A shared soil sample may require the quarter tile below. Preserve the reference's logical slot fallbacks for that tile. Keep the cut-aware result separate from immutable base density.

### Evaluate skylight as a thresholded query

roofMap chooses the highest supported control with value d ≥ 0, say at plane j, and the immediately higher value p < 0. Its roof is j + d / max(1,d−p). Thus the roof lies in [j,j+1). The integer heights consumed by illuminate make most queries binary even though the final light is continuous.

    sky(column, h)
        if any supported value at y ≥ h+1 is nonnegative, return 0
        if every supported value at y ≥ h−1 is negative, return 1
        otherwise the highest nonnegative value is at h or h−1
        request that exact value and its immediate successor
        reproduce the original f32 roof and smoothstep(−0.42,0.64,h−roof)

The first case follows because h−roof ≤ −1. In the second case h−roof > 1. For queries outside the allocated vertical band, preserve the dense shader's clamping and default roof rules. A descending search can skip the certified upper tail, while the first successful obstruction witness ends a binary zero query. Cache a bit mask of known negative and known nonnegative planes. A roof test at a second height can often use the mask without requesting any exact value.

Light(q,sun) reads this sky value. Only when up < 1 does it use the eight horizontal directions at distances 1, 2 and 4 with height offsets 0, 1 and 2. Each uses a supported value and a sky query. Continue to the actual four sun probes unless their running minimum has reached zero. Each level-10 scalar is a signed simplex expression with four controls. Propagate signed minima and maxima through its nonnegative interpolation weights. If the scalar interval is entirely on a constant side of the smoothstep, no exact scalar is needed. Reproduce the packed four-channel UNORM result before trilinear lightAt interpolation.

### Other shading demand

| Consumer | Requests to retain |
|---|---|
| Rock color and gradient | One level-10 simplex with the canonical axis ties, up to eight quarter corners plus four additional knots per slope axis. A uniform neighbor invokes the one-sided rule. Pigment octaves use the shader's own hashes. |
| Near and ridge shadows | Up to six near and seven ridge level-10 samples, each with at most four controls. Preserve multiplication by canopy and cloud terms, zero short circuits and the selected range guards. |
| Plant color and shadow | Site family, orientation, atlas, weather, opening probe, lightAt, rootShade and plantShadow as requested by the actual branch. |
| Water and submerged rock | Wave and wake versions, water edits, transmitted terrain, the eight broad shoreGap corners, its conditional quarter stencil, fine octaves, surf contact, light and reflection probes. |
| Local atmosphere | Eye and hit weather, lighting at the eye and up to five shaft samples in the branch that uses them, and the active atmosphere and weather inputs. Share eye-only values across the frame. |

A particularly important hazard is that the current paged shader has guards based on ownership and origin. lightAt returns all ones when the paged query lies outside the owning core. weather clamps the local climate lookup. Ridge and reflection probes switch their range reference in paged mode. A sparse parity run should emulate the **same virtual page origin and mode as the chosen reference**. Removing these guards in favor of a global query would require an explicit lighting semantics change and a separate visual comparison. The flight survey already records small RGB discrepancies between storage modes.

## 6. Cost for one pixel and one thousand

Assume the ray's earlier intervals are certified clear and it needs one complete 64 m mixed terrain tile at the hit. The estimates count distinct dependencies shared across all consumers in the named stage. A grazing path, a cave or secondary rays can require more tiles. For real routes use the union over all visited tiles. The calculations below deliberately avoid assuming a hit only needs four raw values.

### Terrain stencil

For a rectangular patch with n × m horizontal control positions and two vertical planes, its central box has volume V = 2nm and face count S = 2(nm + 2n + 2m). The required supported controls are the box plus one axial ring, V + S. Computing those exact foundations before any descent needs at most the box plus two Manhattan rings, V + 2S + 4(n+m+2). The extra term counts intersections of two exterior axes. The number of horizontal raw positions is at most nm + 4(n+m) + 4.

For support, the horizontal radius from the central box is at most five controls. Sculpt costs one, fringe one, sideways detours two and the foundation stencil one. The horizontal count is bounded by nm + 10(n+m) + 40. Only raw y = −9 through 55 can require actual rock evaluations. The 65-layer upper bound includes every possible detour and is intentionally pessimistic.

| Sample arrangement | Supported stencil | Initial raw controls | Initial raw XZ positions | Ten extra core-only layers | Maximum raw geology including support |
|---|---:|---:|---:|---:|---:|
| One pixel, one tile | 32 | 80 | 24 | 200 | 5,460 |
| 1,000 pixels sharing that tile | 32 | 80 | 24 | 200 | 5,460 |
| 1,000 adjacent tiles in a 25 × 40 patch | 4,532 | 7,208 | 1,338 | 19,208 | 115,440 |
| 1,000 mutually disjoint tile neighborhoods | 32,000 | 80,000 | 24,000 | 200,000 | 5,460,000 |

The ten-layer scenario adds ten center-only witnesses on every projected supported column, nm + 2(n+m), to the initial raw count. It assumes no fringe excursion, no further unknown layers, no lateral detour and every extra center satisfying the 254 test. The counts include no presumed gain from analytic air. The neighboring patch uses n = 26 and m = 41. At 1080p and a 60° vertical FOV, central rays are about 64 m apart transversely at 60 km. Incidence, terrain slope and camera roll can spread the samples into many more rows. The table describes spatial sharing scenarios. Actual camera costs require traces.

The raw stencil of one tile occupies at most 24 horizontal positions in a 6 × 6 rectangle. If all are in one drainage owner, the bound of 27 per side gives at most 8 × 8 candidate starters. Their reverse search can reach at most 42 × 42 sites, including the extra donor ring. The surveyed halo is bounded by 54 × 54 sites. For the adjacent patch a 30 × 45 raw rectangle gives at most 11 × 13 starters, 45 × 47 source sites and 57 × 59 survey sites. These are bounds **before added support, climate and light**. Near an owner seam, partition by the actual owners and sum. The nontrivial lesson is that even a small exact query can require considerable hydrology. The inverse method avoids rasterizing every cut but cannot promise a small watershed.

For an isolated point in one owner, the corresponding loose bound is 49 candidate reaches, 41² reverse sites and 53² survey sites. A thousand isolated point cuts in distinct owners could request 2.809 million survey positions under that bound, versus 4.624 million for the full graphs, while producing 1,000 final records instead of 16.384 million. A thousand adjacent points may share most of one graph. Count survey calls, receiver tests, forward replay steps and point-reach pairs independently.

### Lighting can dominate a sparse hit

Consider a dry rock sample where lightAt interpolates eight lighting knots over a 2 × 2 XZ square. For each XZ corner the possible roof columns are its own and the eight directions at distances 1, 2 and 4. The first two rings and centers together fill a 6 × 6 set around the square. The outer ring adds 32 new positions, giving **68 distinct roof columns**. The two vertical planes share those columns. There are also at most 8 × 4 × 4 = 128 sun-control references before deduplication.

For a worked example let the lower lighting plane be y = 8 and assume all controls from y = 16 upward are certified negative. The lowest skylight query may require plane 7. Planes 7 through 16 include any needed successor. With a daytime unit sun, the four direct probes stay within this vertical range. Count only nonzero interpolation weights or needed gradient values. All side and direct sun samples lie within four horizontal controls of the central XZ square. Their combined XZ footprint fits a 10 × 10 square even where some sun locations fall between the 68 roof columns.

| Light interpolation requests | Distinct possible roof columns | Roof sign or value positions for the example | All light control positions in bounding box |
|---|---:|---:|---:|
| One sample | 68 | 680 | 1,000 |
| 1,000 samples in that interpolation box | 68 | 680 | 1,000 |
| 1,000 adjacent translated boxes, 25 × 40 | ≤ 1,666 | ≤ 16,660 | ≤ 16,660 |
| 1,000 disjoint boxes | 68,000 | 680,000 | 1,000,000 |

These are upper counts of **requested supported positions** for this lighting example. A sign request may avoid a full value. A supported value can itself trigger support and drainage. The table excludes wider ridge probes, site shadows, eye lighting, sea, atmosphere and the primary terrain stencil. For an individual site whose roof loop starts at y = 9 under the same certified ceiling, at most seven nontrivial planes of four controls remain if the upper tail is also certified ≤ −18. Roots, climate and native shoot work still apply. Compute set unions across those stages before translating counts to time.

## 7. Where the sparse method loses

For a batch in one drainage owner define N as distinct survey sites, E as receiver computations, W as forward replay steps, P as tested point-reach pairs and U as distinct requested Cut records. Let c denote measured unit costs. A useful first model is

    sparse cost = c₁N + c₂E + c₃W + c₄P + c₅U + queue and lookup overhead.

For the full graph N = 4,624 and W ≤ 78,608. The full raster has U = 16,384. The sparse path pays additional lookups and potentially repeated work. Form the crossover from observed costs per owner. A dense graph can win even at small U when the target is near a large confluence. If many queries return to the same owner, retain its graph and sparse cuts. If many cuts are consumed, rasterize the requested rectangle or the whole drainage tile. Promotion starts from the same canonical dependencies.

[Recent GPU D8 work](https://www.rmcjzz.cjw.cn/en/article/doi/10.16232/j.cnki.1001-4179.2026.02.008) illustrates scale-dependent speedups from parallel accumulation and reports agreement on aggregate river-network measures. MicroVoxel needs a stronger criterion because a small change in a branch, cut or rounded sign can change the winning cell. The CPU implementation should establish exact replay first. Port independent query groups to a GPU only after the precision and ordering rules are clear.

Three failure modes merit early attention.

1. A grazing ray over a long forest can demand so many sites and roofs that the sparse lookup overhead exceeds dense local evaluation. Promote hot columns, quarter bricks and light neighborhoods independently. Keep this decision based on measured reuse.
2. A demand queue can create one CPU/GPU synchronization per support layer. Resolve entire paths inside the owner task, group requests for adjacent owners and return completed control records together. Measure time waiting for the slowest dependency.
3. Independent worker caches can repeatedly evict the same graph on distant turns. Coalesce pending values, pin the working set of the current batch and account for one old-plus-new overlap during promotion. Under pressure, reduce the batch instead of marking pending cells clear.

## 8. Smallest falsifiable experiment

**Step one.** A standalone demand replay over frozen coordinates from one near patch, a shoreline, a confluence, karst and a mountain. Compare three producers for the same requested outputs.

* Current complete drainage graph plus complete raster.
* Complete graph with the inverse point brush.
* Lazy receiver graph, reverse donors and ordered replay with the inverse point brush.

Use single points, 24-column tile neighborhoods, 1,000 adjacent points and 1,000 scattered points. Include negative owners and every side and corner of an owner. Compare all six Cut fields bit for bit, then selected intermediate flow, snow, sediment and upstream identities. Include self-loops, zero-flow thresholds, equal grades, shallow breach proposals, flow ties and a source exactly 16 steps from an immediate donor. Any mismatch blocks integration. If the inverse point brush on a complete graph wins both sparse and dense cases, keep that simpler producer and drop lazy graph construction.

**Step two.** Replay signed control demands with the winning drainage producer. Compare raw, foundation, path, supported, raw-quarter and final-quarter values to both the dense page interior and independent world sampler. Exercise −10 and 54 guard-adjacent layers, core thresholds, both fringe limits, a path requiring two detours, a forced descent that loses a sideways escape, and an edited tower above a removed root. Compare threshold-only answers first, then upgrade the same cache entries to exact values and verify them. A stale bound must never stand in for a promoted value.

**Step three.** Generate per-stage dependency traces for the 6 km near view and selected long-range Earth rays. Measure visibility alone, then add plants and shoots, packed light and material, then water and atmosphere. Keep camera directions, versions, page semantics and probe guards identical. Require zero differences in native ownership, face, material, root codes, packed illumination and expected shader outputs on the same backend. Record cold, translated and rapid-turn traces separately.

The decision to continue should depend on total elapsed time and memory for matching results. In particular, report the fraction of cold generation saved after adding the actual light and habitat queries. If stages one and two win but stage three fails, identify which consumer expands the dependency set and address that consumer before changing the traversal architecture.
