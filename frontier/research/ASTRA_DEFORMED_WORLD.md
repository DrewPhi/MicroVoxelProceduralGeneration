# A reversible rock volume with a ray rejection theorem

Research proposal for a new MicroVoxel generator. This changes the world definition. Existing Earth saves, seeds and reference images would remain on their present generator. The construction below is a mathematical prototype. Its visual quality, frame time and geological plausibility are open questions. I analyzed the recorded horizon strip and ran no builds, tests or new renders.

## The question raised by the horizon strip

The [CPU oracle](../world/examples/curved_earth.rs) traces a center-snapped 1/16 m lattice along Q22 sight lines with linear XZ coordinates and radial altitude. Its [recorded strip](../output/flight-new/horizon.png) spans 1,280 azimuths by 76 depression angles at 24 km altitude, seed 1704218804. It includes native rock and an opaque sea when the first cell with y < 0 is entered. It omits ecology and edits. Each ray starts with a new field sampler. These are observations about this view and this algorithm.

Grouping the existing [CSV](../output/flight-new/horizon.csv) by zero steps, miss, rising flag and negative hit height gives the following totals.

| Outcome | Rays | Traversal steps | Mean per ray |
|---|---:|---:|---:|
| Outside the outer shell | 23,040 | 0 | 0 |
| Entered the shell and missed | 20,198 | 83,262,055 | 4,122 |
| First contact at the opaque sea | 4,337 | 6,796,819 | 1,567 |
| Descending rock contact | 47,911 | 79,375,121 | 1,657 |
| Ascending rock contact | 1,794 | 7,707,751 | 4,296 |

The 20,198 nontrivial misses account for **47.0% of 177,141,746 steps**. The longest miss took 8,807 steps. There were 1,554 first contacts beyond the ideal sea horizon at 553.520 km and 240 additional ascending contacts nearer than that distance. The farthest recorded cell center was 677.308 km away. Thus an ascending branch and a fixed distance cutoff answer different questions. A faster generator should particularly help rule out empty intervals on either side of closest approach. Even removing every nontrivial miss step for free would reduce total steps by only about 1.89× if all other counts held fixed. Step costs also differ.

The proposed world represents all possible positive rock mass with a sparse, bounded collection of three-dimensional volumes. The renderer can exclude a whole mountain body from a ray using a short coordinate calculation. A second class of operations only removes material. It never needs evaluation to certify sky where positive rock is already impossible.

## 1. A small exact solid

Use the same flat XZ game chart and radial sight lines as the recorded oracle. Units below are metres for readability. Convert every geometric input to integer cells before evaluation. Let h = 1/16 m, p be a native cell center, and W a reversible integer map defined below. Geological coordinates are q = W(p). The static predicate is

    mass(q) = [q.y ≤ −384 m] OR any positive body containing q
    rock(p) = mass(W(p)) AND no subtractive operation containing p.

Generate the positive bodies from the seed. Apply rivers and caves in the original game coordinates after the deformation so a downhill stream stays downhill. Keep explicit additions, mining, water and vegetation in their normal independent ownership layers. Only W is reversible. Cutting a tunnel deliberately changes the number and connectivity of occupied cells.

### One primitive

An anisotropic capsule is specified by two geological points a,b and an invertible rational linear map T. Define

    F(q) = min over 0 ≤ λ ≤ 1 of |T(q − a − λ(b−a))|².

The body contains q if F(q) ≤ 1. Equal endpoints give an ellipsoid. Construct T by resolving the offset along strike, vertical and transverse axes and dividing by three positive radii. Use rational horizontal directions such as (3,4)/5, (5,12)/13 or their signed permutations. The perpendicular direction is exact. A tilted segment need not be aligned with the axes.

For the native predicate write w = T(q−a) and d = T(b−a). If d = 0, compare w·w against one. Otherwise choose λ by clamping (w·d)/(d·d) to [0,1]. In the interior compare

    (w·w − 1)(d·d) ≤ (w·d)².

Clear positive denominators before evaluating. A wide integer reference can settle equality exactly. Bound the required product width per primitive class before specializing for WGSL. This is a solid membership test and uses no extracted surface.

### A provisional landscape recipe

For a reproducible sketch, use the existing deterministic coordinate hash in [volume_fbm.rs](../world/src/volume_fbm.rs) with separate integer salts for choices. For a signed offset in [−m,m] cells, take a fresh unsigned hash modulo (2m+1) and subtract m in signed arithmetic. Assign the choices in the order below and give each body a stable identifier consisting of its seed domain and local ordinal. The numerical distribution is a proposed art direction. No field has been fitted to the recorded strip.

* **Continental shelves.** In each 32,768 m square seed domain, keep a province with probability 3/4 using two hash bits. Jitter the domain center by up to 4,096 m per horizontal axis. Give it a strike from the rational set above. At altitude −1,100 m place an ellipsoid with radii (26,000, 1,400, 18,000) m. These bodies overlap domain boundaries. At sea level its undeformed cross-sectional area is π × 26 × 18 × (1−(1.1/1.4)²) ≈ 563 km². Overlap and neighboring domains determine final land coverage.
* **Fold belts.** For half the retained provinces add a capsule between offsets −6,144 and +6,144 m along strike. Independently select each endpoint altitude from −1,024 through −448 m. Give it radii (4,096, B, 3,072) m with B in [1,536, 3,072] m. Inclination and neighboring intrusions break the symmetry. Both endpoints lie within the basal mass.
* **Resistant spurs.** At five positions spaced 3,072 m along a belt, start a new body at altitude −640 m. Move its upper endpoint up to 1,280 m along strike and up to 2,560 m across strike. Choose its altitude between 640 and 2,688 m. Use radii (1,024, 512, 768) m. Give independent bodies harder strata near the axial core. A tilted buttress can extend over water even where the base plateau is absent.
* **Beds and weathering.** Assign lithology by the winning body and by oblique bands in geological coordinates, for example floor((2q.y + q.x/4 − q.z/8)/48 m) with exact rational floor. A harder bed can suppress local subtractive weathering, a soluble one can steer caves. Use the same material predicate for mining. Assign overlap by fixed age and identifier. The difference of two winning body scores is also useful for locating candidate joints.

The horizontal domain is an address for random objects. No column sample is an authoritative terrain height. All candidate bodies whose full support can overlap a query must participate, including bodies with origins in other domains. For this recipe a center is at most 4,096 m from the domain center per horizontal axis and the largest body has horizontal radius at most 26,000 m. Include the deformation allowance below. A point query can conservatively consider the adjacent 3 × 3 domains because 4,096 + 26,000 + 342 < 32,768. At most 63 positive body records occur there before the body tests. Longer segments use their entire swept support.

This simple recipe is intentionally falsifiable. A positive body shared by several columns can yield an overhang. For example a narrow capsule from (0,−640,0) to (2,560,2,688,0) m with strike along X and the spur radii contains the upper endpoint. At (2,560,0,0) its horizontal offset from the axis remains greater than 1,024 m throughout the λ range where the vertical offset is within 512 m. That point is outside the capsule. The basal half-space is solid at the same XZ below −384 m. With no other bodies there is rock, air and rock in one column even before carving. Tilt, superposition and genuine 3D differences survive every viewing distance.

## 2. A reversible deformation that ends inside a spatial cube

An ordinary shear X ← X + f(Y,Z) is exactly reversible on integer coordinates. It also repeats indefinitely along X. Multiplying it by an X-dependent gate generally destroys its easy inverse. The following four operations give a compactly supported 3D deformation. They are an application of the additive coupling principle in [NICE](https://arxiv.org/abs/1410.8516) and the integer invertibility used in [Integer Discrete Flows](https://arxiv.org/abs/1905.07376). No training or approximation of a saved world is involved.

Take local signed cell coordinates X,Y,Z centered in a cube of side S cells, S divisible by 32. Let positive_part(t) = max(0,t). Choose signs and a phase φ by the cube's coordinate hash. Use Euclidean distance to the nearest multiple of period S/4 on the integer line.

    f(Y,Z) = sign₁ × min(S/8, positive_part(3S/8 − max(|Y|,|Z|)))
    g(X,Z) = sign₂ × min(S/32,
                          positive_part(3S/8 − max(|X|,|Z|)),
                          floor(distance_to_multiple(X+φ, S/4)/4))

    X₁ = X  + f(Y,Z)
    Y₁ = Y  + g(X₁,Z)
    X₂ = X₁ − f(Y₁,Z)
    Y₂ = Y₁ − g(X₂,Z)
    return (X₂,Y₂,Z).

The inverse runs the assignments backward with reversed signs. Each update's arguments are unchanged by that update. This composition is a commutator of two permutations.

**Compact support.** If |X| ≥ S/2 then |X₁| ≥ 3S/8 and both g values vanish. The two f terms cancel. If |Y| ≥ S/2 then f starts at zero and remains zero after a change of at most S/32. Both g terms cancel. If |Z| ≥ 3S/8 both functions vanish. Thus the global permutation fixes every point outside the cube, including the boundary. By injectivity it maps the interior into itself. Different cubes of a single tiling can choose independent parameters and still invert independently. No transition band or duplicate ownership is needed.

**Displacement.** With fixed sign, g takes values in an interval of width S/32. The final Y change is a difference of two such values. The function f is 1-Lipschitz in Y, so the final X change is at most |Y₁−Y| ≤ S/32 as well. For positive signs and zero phase the center moves up by exactly S/32 in geological space, because the first shear reaches the crest of the triangular wave. This is a real effect even where f is flat.

Use two shifted tilings at each side length

    4096, 1024, 256, 64, 16, 4, 2 metres.

Convert S to cells. The first grid is aligned at zero and the second offset by half a cube in all axes. In the second grid exchange X and Z. Compose in the indicated order from largest to smallest. Choose an independent phase modulo S/4 and signs per cube. Two grids per size give cumulative maximum vertical displacement

    D_y = 2 × (4096+1024+256+64+16+4+2)/32 = 341.375 m.

Each horizontal component moves by at most 170.6875 m because of the exchange. Any positive body has undeformed top ≤ 3,200 m, hence the new rock is bounded by 3,541.375 m. The basal half-space alone cannot rise above −42.625 m. Add half a native cell to a center altitude cap when clipping the curved chart. Omit neither additions nor plant height when proving total scene air.

The piecewise linear phase is a cheap prototype. It can introduce aligned corrugations, repetitive corners and inactive patches. More orientations, a smooth compact profile, varied wavelength and asymmetric erosion are possible, provided each retains a proved bound and exact inverse. Integer permutations preserve count but can separate face neighbors. Invertibility alone offers no guarantee about caves, floating fragments or safe walking.

## 3. Reject a curved ray segment against a whole geological body

The useful test measures separation of **two short line segments in the body's own metric**. It retains the correlation between movement along X, Y and Z. Bounding each axis independently discards that correlation. The test applies to any exact curve walker that can supply an enclosing chord.

### Enclose the addressed cells

Parameterize a physical sight line by slant distance s. In the oracle chart X and Z are linear, while Y = r(s) − R where r is the Euclidean distance to the planet center. Write m for the impact distance of the infinite line. Then

    r″(s) = m²/r(s)³,     0 ≤ r″(s) ≤ 1/r_min.

On a segment of length ℓ with r ≥ r_min > 0 the chord exceeds the curve by at most ℓ²/(8r_min). To prove this, compare chord minus curve with the quadratic of zero endpoints and second derivative −1/r_min. The difference between the error and the quadratic is convex and nonpositive at both ends.

Choose a rational approximation C(t) to the chart chord, 0 ≤ t ≤ 1. Let e bound each component's endpoint approximation error. The native cell center p addressed at t satisfies

    |p − C(t)| ≤ E
    E = (h/2, h/2 + ℓ²/(8r_min), h/2) + e

componentwise, including face ties. Endpoints at exact crossings can be enclosed by rational intervals using the oracle's quadratic signs. Retain the half-cell displacement even with exact endpoints. For r_min = 6,370 km the curvature term is about 0.329 m over 4,096 m, 5.27 m over 16,384 m and 84.3 m over 65,536 m. The estimate applies to slant length. Using a projected horizontal side length without an incidence bound is unsafe.

### Propagate through W

Maintain an affine segment L(t) and component error η with |W_partial(p) − L(t)| ≤ η. Start with C and E. There are two legal ways to process each deformation.

1. **Use its support and worst displacement.** Skip an operation entirely when the current enclosure misses its support. Otherwise keep L fixed and add S/32 to the two affected error components. This even works when the interval crosses several blocks with different phases. For the whole unresolved suffix sum the remaining displacement budgets once. No evaluation of individual suffix phases is required.
2. **Resolve a piece.** When the entire propagated tube lies in a single cube and one affine region of f or the pre-floor part of g, write that shear as q′ = A q + b + ε. Update L′ = A L + b and η′ = |A|η + bound(|ε|), where the matrix absolute value is entrywise. A rounded g term costs less than h on the affected axis. The min and max branches are certified with interval comparisons. At a branch conflict split the ray interval, use the first method for this whole commutator, or locally enclose all competing branches.

The first rule for an unresolved suffix is additive because later functions are evaluated at the actual displaced point and each further displacement is independently bounded. If a skipped stage precedes an evaluated shear, propagate its error through that shear. Keep the whole-operation cap available as a second proof. A structured affine update can lose when its local interval arithmetic overestimates cancellation.

### The rejection theorem

For a body (a,b,T), let

    d² = min over 0 ≤ t,λ ≤ 1 of |T(L(t) − a − λ(b−a))|²
    ε² = sum over rows i of (sum over columns j of |Tᵢⱼ| ηⱼ)².

**If d > 1 + ε, the entire segment visits no occupied center of this body.** Indeed, every addressed p has |T(W(p)−L(t))| ≤ ε. If p were inside the body for some λ, the triangle inequality would imply d ≤ 1 + ε. This contradicts the strict inequality. Equality stays unresolved. The basal half-space is absent whenever min L_y − η_y > −384 m.

Every term can be checked by rational signs. The squared distance is convex quadratic in (t,λ). Evaluate the unconstrained two-variable minimum if its Gram matrix is nonsingular and the solution lies in the unit square. Also minimize along all four edges with a clamped scalar parameter. When the matrix is singular there is a minimizing boundary point. Compare d² − 1 − ε² > 0 and (d² − 1 − ε²)² > 4ε². A common-denominator reference is exact, while interval arithmetic may return unknown instead of overflowing.

**A cheaper separating direction.** Get any candidate vector n in transformed space, perhaps an approximate closest-pair difference, and quantize it to small integers. Compute

    gap = min over t = 0,1 of n·T L(t) − max(n·T a, n·T b)
    uncertainty = sum over j of |(Tᵀ n)ⱼ| ηⱼ.

Reject when gap − uncertainty > 0 and (gap − uncertainty)² > n·n. The entire body projects at most |n| past the axis endpoints. A bad guess merely fails the test. Test the other orientation as needed. This avoids a general wide closest-pair solve in the fast path. It can be tighter than a Euclidean radius when the error is mostly perpendicular to the separating direction.

**Positive and negative use.** If both chord endpoints lie within the same capsule contracted to radius 1−ε with ε ≤ 1, convexity puts the chord inside, and the error bound puts every addressed cell center inside the original body. This certifies uncut mass. A subtractive capsule that covers the whole segment certifies a hole. A union of subtractive operations cannot rescue a segment rejected by all positive bodies. Apply separate positive edit, plant and water tests before reporting air.

### A numerical certificate

Take a 16,384 m slant segment near the tangent, a belt with radii (4,096, 2,048, 3,072) m and a (3,4)/5 strike. Ignore all fine deformation evaluations. With exact chord endpoints the coordinate error bounds become approximately (170.719, 346.674, 170.719) m. Each horizontal transformed numerator is bounded by 1.4 × 170.719 m. Hence ε ≈ 0.19523. A certified minimum normalized axis distance of 1.22 rejects the whole segment even with every deformation unresolved. A distance of 1.18 fails this particular test. It says nothing about the actual hit.

### Traverse intervals, retain exact cells

    intersect the independent rock, sea, plant and edit envelopes
    visit intervals in the original rational event order
    collect only positive bodies whose expanded support can meet the interval
    reject bodies by altitude, horizontal support and separating directions
    if no positive source remains, discharge this terrain interval
    otherwise refine the deformation or split the interval
    where a surviving body might contribute, query intersecting cuts
    when subdivision stops paying, walk native events with the same predicate
    return the earliest surviving cell, face and owner

The [curved event analysis](ASTRA_CURVED_RAYS.md) supplies the exact monotone branches, wall and face ordering. The geometric exclusion can span the minimum because the chord bound uses the whole segment. The final digital walk must handle both branches. Real masks or measured visitation counts are needed to decide when packet sharing pays.

## 4. Rivers on rock contacts, including lower passages

River networks need downstream continuity, confluences and dependence on rock resistance. A network of courses is a useful authoring device. [Génevaux et al.](https://perso.liris.cnrs.fr/egalin/Articles/2013-river-networks.pdf) describe hierarchical drainage graphs, and [Procedural Riverscapes](https://www.cs.purdue.edu/cgvlab/www/resources/papers/Peytavie-Computer_Graphics_Forum-2019-Procedural_Riverscapes.pdf) relates course shape and bed carving to graph attributes. The following adaptation uses a graph of **3D rock contacts**. Its geometry and its cost have not been validated.

### A finite deterministic rule

1. **Nominate stations.** In a 128 m spatial lattice, run a deterministic set of parallel survey lines through undeveloped mass, for example the vertical lines at the four horizontal quarter offsets in each 128 m square, plus two cross-strike lines at fixed vertical offsets in each cube. Use the same world-space lines across shared faces. Enumerate all solid-to-air and air-to-solid transitions, retaining the encountered native face and connected air side. A vertical survey keeps the floor beneath an arch and the floor on top of it. A horizontal survey can expose a hole on a cliff. Deduplicate by native cell and face. Use exact solid and empty intervals for acceleration.
2. **Select a smaller graph.** Keep up to eight stations per cube by stable hash within orientation classes, reserving two potential floor contacts at distinct levels where present. This caps graph density and can miss routes. Each station owns a proposed bed elevation, for example two cells below its solid support. Nominate direct rainfall at a floor only when a prescribed rain-direction ray reaches external air. Sample a small fixed set of directions for rain shadow. A cave spring may instead be supplied by a geological contact. The station and its input depend only on the uncarved mass and material.
3. **Search candidate courses.** Consider stations in a 512 m Euclidean neighborhood with strictly lower proposed bed elevation. For each pair construct a few deterministic horizontal paths, for example a direct course and two offset bends around a resistant region. Use monotone integer interpolation of the two endpoint heads along cumulative path length. A candidate needs supporting rock under the bed at the sampled centerline and a feasible outlet. Reject unsupported spans or require an explicit waterfall landing on a lower supported floor. For an open reach permit cuts up to a chosen depth, for example 64 m, and check the remaining path to open air. A tunnel option instead permits a covered conduit through soluble beds. Retain a stable identifier and classify each route.
4. **Choose a receiver.** Rank feasible candidates by uphill excavation volume, length, inverse drop, hard-rock penalty and exposure. For a concrete integer score in cells one could minimize 8 × removed cells along the pilot trench + 2 × path length + 32 × hard cells + floor(65,536/(1+drop)). Resolve ties lexicographically by endpoint ID and route index. A station with no receiver is a closed basin. All ordinary edges strictly decrease head, hence directed cycles are impossible. A route leaving a tile must reproduce the same absolute endpoints and grade in both owners.
5. **Accumulate a finite upstream supply.** Use nonnegative integer rainfall weights. For each source, add its weight to the first K + 1 stations along its route, with K = 16 as an initial setting. Use sufficiently wide sums. An influence can travel at most 8,192 m along the graph, plus the receiver search, curve excursion, bed brush and survey dependencies. Reverse traversal can identify the actual contributing sources. A strict reach cap permits diminishing downstream discharge when a large upstream subtree falls out of range. This model does not conserve catchment-wide water.
6. **Carve in world coordinates.** Let Q be the local supply in station units. For example use wet channel half-width clamp(1 + floor(√Q), 1, 32) m, a wider erosion corridor on soft strata, and higher banks on resistant material. Widen gradually near a confluence. Give a shared node exactly one bed elevation, with a common downstream tangent chosen by the largest incoming supply. Let a cross-section at lateral distance u remove rock above a prescribed bed plus a rising bank term, such as floor(u²/(2w)) in consistent cell units for width w. Bound that removal by the chosen vertical and lateral support. Use displaced swept sections for outer-bank scour and side channels. Store the cuts as regional geometric operations. Never replace a whole column by a sampled top surface.

The graph depends on the pre-carve volume, so evaluation cannot recursively request the same river while deciding a receiver. Confluences share endpoints. A head drop of one cell per graph edge is enough for acyclicity but says little about a natural gradient. Tune gradient, rainfall, resistance, sinuosity and spacing together. If the graph is too sparse on broad uplands, an alternative is to author coarse 3D trunk portals with assigned heads, then route tributaries into those shared outlets. That would be a new constraint on drainage.

### What the river rule guarantees

The rule constructs downward paths and bounded operations. The pilot trench test can be made exact by walking every native centerline station. Coarse samples alone cannot guarantee that a one-cell hole will not leak. Independent cuts may intersect and sever a bed. A later cave may capture the stream. The dry terrain can allow this as a sink. If visible flowing water is required, validate the final wetted volume against the union of cuts, grow connected water only from a source, and classify open outlets explicitly. A static discharge score cannot provide velocity, free surfaces or mass conservation. Landscape erosion remains separate from the live water simulation.

The graph is lower dimensional than the surrounding rock but need not be single-valued over XZ. It has no authority over unrelated rock, and a vertical shaft can connect two stations with identical XZ. Deciding whether a rock cell exists never consults a highest-surface array. Highest-only drainage would lose springs, covered reaches and interlocking valleys.

## 5. Unusual caves with explicit connectivity

Use a separate 3D graph for dissolution. [KarstNSim](https://www.sciencedirect.com/science/article/pii/S0022169424002725) is evidence that graph costs informed by geology are useful for arranging conduits. [Procedural generation of 3D karst caves with speleothems](https://www.sciencedirect.com/science/article/pii/S0097849321002132) is a further model for the range of forms. Neither study establishes the real-time cost of this generator.

An implementable first cave system uses 1,024 m cubes with a 32 m interior lattice. Each cube face has a shared, deterministic list of zero to two portals. Derive that list from the ordered pair of neighboring cube IDs and the absolute face coordinates. Place endpoints at half-open cell centers inside a short common crossing tube. Include entrance candidates where a fault intersects an exposed cliff face. Use uncarved rock, a geological bedding label, fault proximity and water-table bands to price passage through lattice edges.

    choose the lowest shared portal or a deterministic interior sump as an outlet
    assign positive integer travel costs to 26-neighbor edges
    reduce cost near soluble beds, joint intersections and older water tables
    run one shortest-path search from the outlet with deterministic tie order
    connect inlets and selected interior seeds through those paths
    add one alternate high-level route around a chosen obstruction
    turn path segments into subtractive swept volumes in world coordinates

Edge cost can include a penalty for crossing hard strata and a smaller penalty for losing alignment with a fracture. To enforce turn cost, include the incoming direction in the state. Allow underground climbs for old pressure-driven passages. The active surface river rule retains downhill head. Branches that merge attract thicker passages. Give each portal a shared throat radius independent of either owner’s internal routes.

Three deterministic features would make useful art and collision fixtures.

* **A split-level siphon** uses a narrow inclined tube through a soluble layer with a low flooded elbow. A parallel dry bypass follows a former water table 35 m higher. The vertical overlap exposes whether the generator accidentally keeps only one floor.
* **A pierced rib** places two broad galleries across a strong ridge, with a narrow cross-joint at their midpoint. Restrict cavity expansion near a resistant layer to retain a hanging stone bridge. Test the final bridge for face connectivity to both banks.
* **A daylight shaft above a bell chamber** widens a 2 m fault tube into an elongated 40 m cavity. Continue the upper throat until an exterior-air witness is found. Add thin drapery by protecting a bounded subvolume from dissolution only where it is anchored. A freestanding decoration would be a new positive body and would need inclusion in the sky index.

**A native connectivity guarantee.** Clear every cell whose center is within √3 h/2 of a chosen continuous centerline, in addition to the artistic gallery. Every grid cube touched by that centerline has a center within this radius. At an edge or corner contact the incident cubes include the intermediate face neighbors, provided equality is included. Their union contains a six-connected air path along the centerline. Use a slightly larger rational radius such as h for easy integer comparisons. Shared tubes must overlap this guaranteed core. A player needs additional clearance. For a spherical body of radius a expand the guaranteed radius to at least a + √3 h/2 and verify the gameplay sweep. Water, later edits or independent fills can obstruct it.

Topology belongs to the subtractive graph and the composite predicate. A continuous reversible map alone cannot drill a new tunnel into a sphere. Applying W after cutting could tear apart a one-cell staircase. Carving after W avoids both problems for the guaranteed core.

## 6. Counterexamples and cost limits

### Thin uncertainty remains expensive at a tangent

On a ray tangent to a radius R, an unresolved band of thickness δ above it covers physical length 2√(2Rδ + δ²). This is actual geometric amplification, independent of processor speed.

| Residual δ | Tangent interval length | Length in native cell widths |
|---:|---:|---:|
| 341.375 m | 131.908 km | 2,110,525 |
| 1 m | 7.139 km | 114,227 |
| 6.25 cm | 1.785 km | 28,557 |
| 3.125 cm | 1.262 km | 20,193 |

Thus even a half-cell bound is insufficient to prove efficient grazing traversal by itself. Consider a ray parallel to the crest of a very long ridge whose upper bound lies one cell above every actual tooth. The geometric test can keep an entire interval alive until it knows the missing tooth positions. The table gives interval lengths. A stronger certificate can resolve the entire interval in a single step. An adversarial arrangement of independent edited cells can defeat any base-generator bound.

### A reversible map can be awful for traversal

Each local update in the proposed commutator has a displacement function with maximum-norm slope at most one before rounding. Starting with component error e, a naïve sequence of four independent interval updates can grow successive maxima to 2e, 3e, 5e and 8e. Seven such conservative passes inflate 3.125 cm to 65,536 m. Two inverse operations may cancel exactly in the world while the intervals retain both errors. Always intersect available bounds or retain the smaller proven displacement envelope. Track measured acceptance of the affine refinement separately.

Fourteen commutators cost 56 scalar shear updates at a fully evaluated point, before support checks, body tests or cuts. At one million active rays and ten full evaluations per ray that is 560 million updates per frame. Evaluating the entire map just to classify high sky would be a poor design. The cheap result must come from discarding large regions before those updates.

Compact support also has an artistic price. The cube boundaries are stationary for each tiling. The shift and axis exchange mitigate aligned clear strips but do not establish isotropy. Uncarved ellipsoids tend to look like smoothly inflated islands. A few parallel capsule belts can read as artificial embankments. Measure repeated ridge orientations, long flat summit runs and silhouette spectra before committing to a production art direction.

### Global hydrology is a distinct cost

A 32.768 km square region and 4,096 m vertical band contain 256 × 256 × 32 = 2,097,152 potential 128 m station cubes. At eight stations per cube the theoretical cap is 16,777,216 stations. A direct scan of the entire survey volume can reintroduce the cold generation problem even though the underlying mass is compact. Only request stations that can contribute to a candidate reach, prove uniform cubes before searching for contacts and cache the resulting graph with its full source version.

A single 1,024 m cave domain at 32 m spacing has 32³ = 32,768 interior lattice sites and up to 851,968 directed neighbor visits before portal and route work. Explicit heading state can multiply the state count by 26. Generating one such graph for every distant ray is implausible. Decide from cheap geological gates whether a cave system can exist, then use the same domain graph for every intersecting ray and simulation query. A high-resolution distant cave entrance cannot be skipped merely because its projected footprint is small.

The finite flow horizon has a concrete defect. Feed 100 units at the head of a 17-edge trunk with no intermediate rainfall. With K = 16 the first 17 nodes receive 100 and the last receives zero. A real river would need storage, a loss process or continuity across the boundary. If coherent regional water is essential, replace the finite model with persistent basin summaries and conserved boundary fluxes, or constrain generation by a precomputed global watershed graph. Charge the additional dependencies to the design.

## 7. A discriminating prototype

1. **One positive body and one local warp.** Pick a tilted capsule and a submerged plate. Enumerate a bounded native fixture independently. Verify the inverse for every addressed point, support at cube faces, exact capsule membership and agreement of each interval rejection with direct cell enumeration. Include a grazing segment where endpoint-only rejection would miss a crest.
2. **A regional rock-only scene.** Turn on the proposed plate, belt and spur recipe. Freeze the optical conventions of the existing 97,280-ray strip. Compare four traversals of the same new world using direct native queries, body altitude bounds, chord separation with only displacement budgets and chord separation with selected affine updates. Measure positive bodies considered, unresolved length, native predicates, wide arithmetic fallbacks, memory traffic and latency by ray class. Use a wide scalar oracle on a representative subset of difficult cases. Report the resulting silhouette and count of rising contacts. Because the terrain changes, use Earth’s records only as an artistic and workload reference.
3. **One full catchment with a lower gallery.** Give it an exposed upper course, a buried lower path, a shaft, a mouth and an edited bypass. Independently check downstream grade, continuity of the cleared native passage, player clearance, detached mass, shared portals, wet connectivity and edits. Compare isolated and overlapping demands for the same river and cave graphs. A beautifully shaded image cannot reveal a hidden impermeable cell.
4. **Only then add the shared scene costs.** Repeat with actual trees, live water, edits, lighting, rapid bank and cold turns. Require matched sample rays, source version and shading. Publish end-to-end time and memory alongside primitive counts. A faster empty-ray method is useful only if its arithmetic and graph costs leave enough budget for the full scene.

The strongest claim justified here is that compact integer deformations, bounded positive bodies and subtractive geometry admit a conservative ray rejection independent of the number of native cells crossed. The number of intervals that remain ambiguous is scene-dependent. Neither this theorem nor the recorded Earth strip establishes real-time performance or compelling landscapes. Those are the two central experiments.
