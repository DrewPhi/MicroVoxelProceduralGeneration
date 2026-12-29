# Curved sight lines through the existing Earth lattice

Mathematical design for the 6.8 Earth renderer. No engine changes, new timing runs or hardware tests accompany this study. The geometric numbers below are calculations for an ideal spherical planet with radius 6,371 km. The workload baseline comes from [the flight survey](../docs/history/LONG_RANGE_FLIGHT.md).

## Decision

Use a camera-centered orthographic chart for the existing unbounded flat game. Keep native X and Z exactly linear. Make native altitude equal the radial distance of the physical sight line above the spherical datum. Transform the **vertical cell boundaries** once into squared-radius space. A ray then has two linear coordinates and one quadratic coordinate. Split at its single minimum and keep the existing empty-box proofs on each monotone part. Exact comparison requires only integer signs. No trigonometric functions, iterative nonlinear ray integration or tessellation are needed for visibility.

There is one essential choice. The camera-centered chart gives a spherical horizon to every observer and preserves the local scale, seed, addresses and ordinary collision field everywhere. Its mapping of distant XZ positions to a sphere varies with the observer. It cannot provide a single rigid spherical planet for all observers. For mutually consistent geocentric trajectories, choose a fixed geographic chart and pay the cost of position-dependent local scale and orientation. No isometry maps a flat plane to a sphere on an open patch. The distinction matters for long-range projectiles, multiplayer and flight navigation.

Start with a scalar integer oracle and a CPU or GPU page-demand recorder. The best first integration target is exact geometry on the existing seed, without a separate flat near pass. Keep the current flat renderer as a regression fixture. Verify a curved frame with the independent curved oracle.

## 1. Geometry and conventions

Use **cells** in all integer calculations. Let R = 101,936,000 cells, H be the eye height above sea level, ρ = R + H, and d = (u,v,w) be the signed Q22 integer direction. Write D = u² + v² + w², M = u² + w². The following parameter t is in cells per direction unit, so physical slant distance in metres is t √D / 16. The model begins at the center of the snapped eye cell as in [the current shader](../renderer/src/bin/volume_fbm/trace.wgsl). For now take the shader's generated d as input to the oracle. A later change to continuous eye offsets or direction precision requires a new declared sample convention.

The terrain shader subtracts a 90 m datum offset. Its sea level is −1,440 cells. Add 1,440 to a shader Y address before using it as an altitude here, then subtract it again when calling the existing classifier. Never adjust a noise coordinate for curvature.

In eye-centered tangent axes, the physical straight line has Cartesian coordinates (ut, ρ + vt, wt) relative to the planet center. The inverse map into the current flat game's address space is

    X(t) = Xeye + ut
    Z(t) = Zeye + wt
    Y(t) = sqrt(ρ² + 2ρvt + Dt²) − R.

In the other direction, a game point at offsets x,z and altitude y has tangent-frame position

    (x, sqrt((R+y)² − x² − z²) − ρ, z).

Use the positive root within the visible hemisphere. Rasterized objects, runway markings, shadow queries, physics aim tests and reflected rays need a consistent description of this map. In particular, a transformed native voxel has curved top and bottom boundaries in physical space. The authoritative cube remains axis-aligned in chart space.

The map fixes the eye and has identity first derivative there. Its exact departure from a straight ray in the flat game is

    Y(t) − (H + vt) = Mt² / (sqrt((ρ + vt)² + Mt²) + ρ + vt).

Near sea level a horizontal ray rises about 0.785 mm at 100 m, 7.06 mm at 300 m, 7.85 cm at 1 km and 2.825 m at 6 km. For arbitrarily close crossings even a submillimetre difference can change the first voxel. Applying curvature only beyond a flat near cutoff would change ray phase and can open a seam. Use one equation at all distances. Retain the exact old cell occupancy and body sweep rules. Use this same curved optical query wherever a gameplay pick must agree with the crosshair. Flat ballistic simulation and global spherical ballistics are separate game decisions.

### Horizon and limits

For a proven opaque radius a and upper envelope b, the greatest slant distance potentially reaching a feature while grazing the interior is

    sqrt(ρ² − a²) + sqrt(b² − a²).

At H = 24 km, a at the datum and b at 3,674 m elevation, the two terms are 553.520 km and 216.397 km. The limit approaches 769.917 km. A ray that clears the sea can hit a mountain on its ascending branch. Stopping at the minimum or first datum horizon is incorrect. The calculation assumes uninterrupted opacity through a. At an illustrative floor 650 m below datum the bound becomes 795.705 km. Include the native half-cell Y boundary, waves, canopy, edits, aircraft and separate transmission rules in actual limits. A dry tunnel, unbounded authored structure or submerged camera may require another bound. See [the shell analysis](ASTRA_NATIVE_VISIBILITY.md#the-curved-horizon-changes-the-calculation).

The present camera range of 256 km is a software boundary. An 800 km test cap allows arithmetic design for the examples above. It is not a universal visibility guarantee. Use a per-query upper bound and check it before selecting the arithmetic kernel.

## 2. Which curvature construction?

| Construction | Exact property | Cost or restriction |
|---|---|---|
| Camera-centered orthographic XZ, radial Y | Every unmodified altitude shell is a sphere. Every eye has unit local scale. | World-space positions projected on a shared globe depend on the eye. XZ events are rational. |
| Fixed regional orthographic XZ, radial Y | One time-independent embedding with mutually consistent physical straight lines. | Local vehicle orientation, gravity, projection and physics scales depend on location. Restricted to one chart. |
| Camera-centered stereographic XZ, radial Y | Radial columns and a conformal spherical surface at the datum. | XZ boundary times become rational functions. Elevated eyes have a scale change unless the chart scale tracks eye height. |
| Azimuthal equidistant XZ | Ground radius matches spherical geodesic distance from the eye's foot. | Exact half-cell tests involve angular functions. A certified transcendental implementation is substantially harder. |
| Quadratic sag added to flat Y | Simple polynomial lift. | The datum surface becomes a paraboloid. At 770 km projected offset its drop differs from the sphere by about 171 m. |

For the first two options, compare [PROJ's orthographic projection](https://proj.org/en/stable/operations/projections/ortho.html) and [geocentric versus local Cartesian coordinates](https://geographiclib.sourceforge.io/html/CartConvert.1.html). The extension to altitude shells, native ownership and the integer traversal here are design choices.

**Fixed chart.** Let p₀ be the camera's geocentric Cartesian position and d its quantized direction in that fixed frame. The formulas below replace ρ² with |p₀|² and ρv with p₀·d. XZ still change linearly. Mapping a snapped chart camera to the sphere can introduce an irrational Y component. Either define a checked high-precision fixed-point geocentric camera as canonical, or retain the square root and compare expressions of the form A + B√C by signs and squared products. The latter needs wider arithmetic. At a projected radius r on the datum the radial surface scale per chart metre is 1 / sqrt(1−r²/R²), and the local up direction tilts by asin(r/R). At 770 km this is about 1.00738 and 6.94°. Recentring this fixed chart by silently changing its anchor changes the world. A rigid change of geocentric basis that carries the same original chart through the calculation is safe.

**Stereographic alternative.** Let S be the scale radius, typically R. Define X−Xeye = uλ and Z−Zeye = wλ. For radial distance r and k = Mλ²/(4S²), inverse stereographic coordinates relative to the planet center are

    r (uλ/S, 1−k, wλ/S) / (1+k).

Equating this to the original physical line gives

    t = ρ λ / [S(1−k) − vλ]
    r = ρ (1+k) / [1−k−vλ/S].

The denominator is positive on the intended chart. The derivative dt/dλ is ρS(1+k) divided by the squared denominator, so order is preserved. Every horizontal wall fixes rational λ. Comparing r against a vertical wall reduces to a quadratic sign in λ after clearing the denominator. The minimum still occurs at t = −ρv/D. It can be compared with any horizontal event using the rational t above. This is a viable second construction if radial columns matter. With S = R the local horizontal chart velocity is R/ρ times physical velocity, about 0.99625 at 24 km. Choosing S = ρ restores the local scale but makes the mapping change as altitude changes. The [stereographic projection](https://proj.org/en/stable/operations/projections/stere.html) also changes how the chart's distances relate to the ground.

**Distortion measurements.** At ground map offsets of 256, 550 and 770 km the orthographic arc excess R asin(r/R) − r is about 69 m, 685 m and 1,887 m respectively. Stereographic arc deficits r − 2R atan(r/(2R)) are about 34 m, 341 m and 935 m. These quantify different positions of the same seeded feature under different maps. They are unrelated to the arithmetic error of the native traversal. A small sag error cannot certify a matching hit near a tangent.

## 3. Exact traversal without a square-root decision

The following algorithm uses the first chart. All clocks and addresses are relative to the original eye. A restart on a page, edit, water cell or work queue preserves that clock.

### Events

Instead of taking a square root at each step define a monotone transform of altitude

    J(y) = (y−H) + (y−H)²/(2ρ)
    J(Y(t)) = vt + Dt²/(2ρ).

J is strictly increasing for y > −R. A vertical boundary b = k + 1/2 is crossed when J(Y(t)) reaches J(b). Use the doubled positive radius B = 2R + 2k + 1. For any nonnegative rational t = n/m, m > 0, the exact sign of Y(t) − b is the sign of

    P(n,m,B) = 4D n² + 8ρvnm + (2ρ−B)(2ρ+B)m².

A horizontal crossing is a rational event with n = 2q + 1 and m = 2|dᵢ| after q crossings of that axis. Omit zero components. Compare X and Z by cross multiplication. Compare a horizontal event with a Y event by P while respecting the current branch. Equality means advance all tied axes. Choose X before Y before Z for the reported face, as in the flat oracle.

For v < 0, define t₀ = −ρv/D. Before t₀ Y decreases. After it Y increases. For v ≥ 0 there is only the increasing branch. A rational time precedes the turn if Dn + ρvm < 0. At the minimum, the sign of Y − b is exactly

    sign(4ρ² M − B² D).

If the minimum equals a Y wall, the ray **touches it without changing Y cell**. Discard both coincident Y crossings. With forward ownership, the cell immediately above that boundary owns the tangent. Any horizontal event exactly at t₀ still advances. At a turn within a cell, retain the existing entry face and never count a second visit solely because of splitting. Explicitly test the start, turn and end policies in the oracle.

There is a useful check on the special case. With integer ρ, integer direction and an odd doubled Y wall radius B, exact tangency at that wall is impossible. Divide any common power of two out of the direction. Equality 4ρ² M = B² D would force D divisible by four. Three integer squares sum to zero modulo four only if all three integers are even, contradicting the reduction. Near tangencies can still be arbitrarily difficult for floating arithmetic. This argument does not cover an unsnapped eye, the smooth sea datum or arbitrary bound surfaces.

### Exit a proved-empty box

On one monotone branch the existing classifier still proves facts about indexed cells. Its weighted box may be suboptimal if it uses the original v, but remains safe if the box is valid for every enclosed cell and uses the correct current sign. Use the local slope estimate (ρv + Dt) / (R + Y(t)) to choose weights. The proof uses the integer extents and density budget. Recheck any straight-line predictor, beam or proof that depends on an actual trajectory instead of a Cartesian set of cells.

    Let h be the earlier valid X or Z exit of the box.
    Let e be the earlier of h and the end of the monotone branch.
    Let b be the first Y boundary outside the box in the branch direction.
    Decide whether Y has crossed b by e using P or the minimum sign.
    If yes, choose that Y event, advancing any tied horizontal events.
    Otherwise choose e, preserving the turn or end marker if appropriate.
    Recover all three forward-owned cell indices at the chosen event.

For a decreasing branch, crossing by e means P ≤ 0, excluding a tangent. For an increasing branch it means P ≥ 0, with a candidate boundary strictly ahead of the current cell. Two Y events on the same branch are ordered by their wall indices. A Y event can remain symbolic as (branch, wall). This also permits exact comparisons between independently generated terrain, sea and edit results.

### Recover the cursor at a skipped event

At a rational horizontal event the count of another horizontal axis j is

    floor((2 n |dⱼ| + m) / (2m)).

Recover Y by finding the unique cell whose two walls bracket the altitude, using P. Accept a floating guess only after checking both walls with forward ownership. At an increasing crossing Y is the upper cell, at a decreasing crossing it is the lower cell.

At a winning Y event the new Y index is known. For each horizontal axis find the number of its half-integer wall events at or before that Y event. A comparison is a predicate on integer crossing indices. First compare the candidate horizontal time to the current branch endpoints. Earlier branches count automatically and later branches never count. Inside this branch evaluate P at that rational time against the chosen Y wall. On descent a horizontal event at or before the Y event has P ≥ 0. On ascent it has P ≤ 0. Find the last true index by binary search. A root estimate can initialize the search, followed by exact checks of the two adjacent crossings and exponential bracketing if needed. Restrict the search to the skipped box. After a 16 m skip there are at most 256 cell widths per axis in that tile.

For a physical starting bound or page entry, intersect the X, Z and Y slabs on each branch using the same event order. The latest entry must precede the earliest exit for a positive-length visit. Skip zero-duration corner contacts. A discrete far endpoint with inclusive entry is a separate contract. An XZ page reached on both branches may require two disjoint altitude intervals. The lateral ownership test is the half-open interval from the **first cell center minus half a cell** to the **last center plus half a cell**. For negative motion the forward owner is the cell on the negative side.

### Depth and reduction

The old key |p−eye|₁ fails after the minimum. Let Cx,Cz be absolute horizontal crossing counts and Y₀ the forward-owned integer cell at the turn. The exact rank is

    Cx + Cz + (H − Ycell)                         descending
    Cx + Cz + (H − Y₀) + (Ycell − Y₀)           ascending after a turn
    Cx + Cz + (Ycell − H)                        increasing from start.

Each actual crossing increases the rank by the number of axes crossed. This works within one primary ray. Resolve equal ranks using canonical owner and material rules. An alternative saves the minimum-cell calculation by sorting the branch bit first and using Cx+Cz−Ycell on descent and Cx+Cz+Ycell on ascent, biased into a nonnegative field. Any cell straddling the turn keeps its original branch of entry. Allocate an explicit miss sentinel beyond all possible keys. A new page starting after the turn must account for a possible cell spanning it.

Store enough information to reconstruct the winning event exactly. For display depth at a Y wall define C = ρ² − (R+b)² and Δ = ρ²v² − DC. The two roots are (−ρv ± √Δ)/D. For descent from above the wall, use C / (−ρv + √Δ) to avoid subtraction. In general choose the root with the numerically safe sum and recover the other from their product C/D. Form Δ as an exact integer after clearing the factor of four, then convert its magnitude for the display calculation. A rounded f32 depth at 770 km can differ by a whole native cell between adjacent representable values. Keep the rank or symbolic event authoritative for composition, clipping and resumed traversal.

### Range clipping

For a horizon survey, use the analytically sufficient shell exit as the end event. A finite diagnostic limit can be a rational parameter n/m, for example an explicitly declared Q22 parameter cap. That cap and an exact Euclidean slant cap are slightly different. For a true slant cap L in integer cells, a horizontal event is eligible if n²D ≤ L²m². At the cap a Y wall sign is

    sign((4ρ² + 4L² − B²) √D + 8ρvL).

Check operand signs before squaring opposing magnitudes. Compare the turn against the cap in the same manner. These squared expressions can exceed 128 bits. Use an arbitrary-width oracle and a checked wider or CPU fallback for unresolved cap cases. A ray whose cap demonstrably lies beyond all eligible intervals needs no such comparison.

## 4. A practical GPU predicate

Implement unsigned multiword operations with explicit carry, borrow, sign extraction and 16-bit partial products. Keep the exact result independent of compiler floating-point choices. See [WGSL arithmetic and accuracy](https://www.w3.org/TR/WGSL/) and the general filtering principle in [Shewchuk's robust predicates](https://www.cs.cmu.edu/~quake/robust.html). The following bounds assume a checked input domain. Widen or route an exceptional query to the scalar oracle when a premise fails.

### Baseline and a cheaper modular sign

For the ordinary 800 km envelope, a center-snapped Q22 ray satisfies |dᵢ| ≤ 2²² and D < 2⁴⁵. At a horizontal crossing within the envelope, n < 2²⁵ and m ≤ 2²³. For H and b within 32 km of sea level we have ρ < 2²⁷, B < 2²⁸. The separate terms in P fit signed 128 bits by a large margin, as do the turn sign and XZ comparisons. A four-limb baseline is simple to audit. Evaluate the turn with its separate formula. Substituting its large rational numerator and denominator directly into P would invalidate those bit budgets.

The stronger optimization follows from cancellation. Write r = R + Y(t) and r_b = R + b. Then

    P = 4m² (r − r_b) (r + r_b).

Throughout the stated envelope r + r_b < 2²⁸. If |Y(t) − b| < 2¹⁹ cells, then |P| < 2⁹⁵. The **low 96 bits of the polynomial suffice to determine its exact sign**, including equality. All intermediate products and sums may wrap modulo 2⁹⁶. Use unsigned limbs and inspect the final top bit. This condition is usually cheap inside terrain because 2¹⁹ cells is 32.768 km. A prior branch clip to the local altitude band can prove it. Alternatively use the radial distance's 1-Lipschitz bound from an already known cell plus the maximum slant distance to this event. A horizontal box side alone gives no slant bound on a steep ray. Use the four-limb version outside the proven region.

One useful factorization reduces the number of long products. Set A = 2ρ − B, E = 2ρ + B and form

    P = (4 D n + 8 ρ v m) n + ((A m) E) m.

All multipliers on the right of a parenthesis fit one limb, with explicit signed handling where needed. Precompute D and the signed ρv, share n and m across wall checks, and derive adjacent wall signs by differencing B². For the next higher wall B increases by two, so P decreases by 4(B+1)m². This gives a cheap verifier for an estimated altitude cell. Profile this version first.

### Optional two-word filter for horizontal events

At a horizontal event one Cartesian displacement is exactly a half-integer. Round the other two to the nearest 1/128 cell using quotient and remainder of n|dᵢ| divided by m. A float estimate of the integer quotient is acceptable when its integer residual is checked in full width, corrected and proved in [0,m). A remainder below 2²³ can be multiplied by 128 safely in one u32. Handle negative signs symmetrically. Name the resulting Q7 Cartesian displacements X,L,Z with L vertical.

The error in radial length is at most √2/2 Q7 units by the reverse triangle inequality. Define

    a = 128(H−b) + L
    Bq = 128(2R+H+b) + L
    Cq = 128(R+b)
    Pq = X² + Z² + a Bq.

If |Pq| > 2Cq + 1 its sign is certain, as the estimated radius differs from Cq by more than one Q7 unit. Otherwise use the exact P. This filter returns no geometric approximation. It only avoids the full calculation for separated events.

At 800 km the displacement vector length is bounded by 12.8 million cells. In Q7, X² + Z² is below 2.69 × 10¹⁸ after rounding. With |H|,|b| ≤ 32 km, Bq is between 24.3 and 28.0 billion, fitting 35 unsigned bits. If |a| ≥ 2²⁷, its product with Bq dominates X² + Z² by more than the uncertainty threshold, so return the sign of a. Otherwise the product magnitude is below 3.76 × 10¹⁸ and the sum fits signed 64 bits. Compute Bq in parts and keep its high bits. Never construct it in a single word. Benchmark against the 96-bit direct path. Extra divisions and divergent fallback can cost more than three-limb arithmetic.

### Local bounds and forecasting

For physical slant coordinate s, the radial function r(s) has second derivative equal to the squared impact distance divided by r(s)³, hence between zero and 1/r_min on any interval with radial lower bound r_min. The chord lies above the curve by at most ℓ²/(8r_min) for interval length ℓ. This follows by comparing their difference with a parabola of constant second derivative −1/r_min and zero endpoints. A tangent is a lower bound. In J coordinates the quadratic makes the chord error exactly ℓ²/(8ρ) at the midpoint.

At a 6,370 km lower radius the bounds for 64 m, 256 m, 1,024 m and 12,288 m are about 0.080 mm, 1.29 mm, 2.06 cm and 2.96 m. Carry the full error, endpoint roundoff and center displacement when testing beams. A short segment with little curvature can reuse a linear empty-box proof if the **enclosed** tube is empty. Its endpoint is still recovered on the original quadratic. [Interval and affine methods for implicit ray tracing](https://www.vacet.org/publications/Knoll_CGF-implicits-2009.pdf) give related techniques for enclosing a ray interval.

### Avoid precision losses outside the predicate

* Keep absolute cell addresses in integers, subtract the eye in integer space and only then convert a bounded local difference to f32. In [highlands.rs](../renderer/src/highlands.rs), audit the path from camera position through floor(position × 16) and the f32 eye upload. f32 cannot distinguish all integer cells beyond 2²⁴ cells, about 1,049 km from the chosen origin. A valid 770 km ray can exceed that absolute coordinate.
* The direction quantization itself can produce up to about 0.159 m of transverse displacement at 770 km for an ideally normalized direction rounded to Q22. Preserve the actual Q22 words for parity. If the intended ray is closer to a high-precision pinhole ray, generate a new direction from an integer or f64 basis. Q26 reduces that ideal quantization bound to about 9.94 mm but adds eight bits to squared-direction products. Recompute every limb budget.
* Replace the old doubled-parameter cutoff of 1.96, 10,000,000 sentinels, axis times packed into water tokens and all straight distances in page selection. An 800 km ray has 12.8 million cells of slant length. A miss is a tagged state. The old two-round quotient correction and close-crossing tests need separate proofs at the longer range.
* A reflected ray should stay in the primary eye's chart. Start it at its geocentric surface point with the reflected Cartesian direction. Its XZ remain linear and its squared altitude uses that origin's dot product. Recentring on the reflection point changes the map. Use the same rule for secondary lighting that is meant to obey spherical geometry.

## 5. Reject work before building a page

The [recorded 256 km cockpit still](../docs/history/LONG_RANGE_FLIGHT.md#moving-camera-and-native-hit-checks) selected 396 flat pages. A simple 90° horizontal sector to 256 km covers the area of about 341 of the 12.288 km square cores before grid boundaries, near exclusions and actual camera orientation. The area ratio is only a scale check. Still, many pages can genuinely touch samples. A stronger frustum test alone is unlikely to remove most demand. At 770 km the same sector has the area of about 3,084 cores.

### Inverse visibility for a horizontal node

For a horizontal offset r and target altitude b, the downward slope required to see that point is

    g_b(r) = [ρ − sqrt((R+b)² − r²)] / r.

Here r is horizontal range, distinct from the radial length in the predicate section. For an elevated camera and r > 0 the derivative is

    g′_b(r) = [(R+b)² / sqrt((R+b)² − r²) − ρ] / r².

It has a minimum of g at r* = (R+b) sqrt(1−((R+b)/ρ)²) when b < H. For a horizontal box with nearest and farthest distances r₁,r₂ and certified altitude interval [a,b], every possible ray slope −v/√M lies in

    [min g_b(r), max g_a(r)] over r₁ ≤ r ≤ r₂.

The minimum is attained at a clamped r* or an endpoint. The maximum is at an endpoint. This includes the interior tangent that a corner-only projection can miss. For a box containing the eye, vertical rays or an envelope extending above the camera, handle the singular and endpoint cases explicitly or retain the parent mask. Use outward numerical bounds. It is safe to choose a looser interval and perform the following exact tests.

Sort the actual quantized pixel directions into azimuth and depression bins, or store min/max direction envelopes on a tree of small screen rectangles. Intersect the node's azimuth span and slope interval with this directory. Account for angle wrapping, bank and cockpit orientation. A fully opaque cockpit mask can remove samples if their opacity and depth precedence are known. A pinhole rectangle estimated from unquantized directions is only a scheduling hint without an error bound.

For each survivor intersect the actual XZ line with the horizontal slab using rational comparisons. Clamp to eligible range and prior winners. The maximum altitude over this interval occurs at an endpoint and the minimum is at a clamped turn. Test both against the native Y walls with P. This yields a pixel mask and up to two branch intervals per pixel. If a mask becomes empty, skip the entire source, including drainage. For a small surviving mask, a per-ray 2D DDA with these same altitude tests can be cheaper than more packet subdivision.

### Why subdivide the source demand?

Consider a level camera at 960 × 540 and 60° vertical FOV, with focal length 467.65 pixels. Center an idealized transverse span S at projected range r. Approximate the central horizontal footprint by f S/r. Use the exact central-axis slope range above over r ± S/2, multiplied by f, for the vertical span. Assume **only for sensitivity** that the unresolved altitude band is 0 to 128 m.

| Range | Node side | Horizontal px | Vertical px | Footprint product |
|---:|---:|---:|---:|---:|
| 128 km | 12,288 m | 44.89 | 8.43 | 379 |
| 128 km | 1,024 m | 3.74 | 1.13 | 4.23 |
| 256 km | 12,288 m | 22.45 | 1.88 | 42.3 |
| 256 km | 1,024 m | 1.87 | 0.371 | 0.695 |
| 550 km | 12,288 m | 10.45 | 0.113 | 1.18 |
| 550 km | 1,024 m | 0.871 | 0.109 | 0.095 |

These are geometric proxies. The product can be interpreted as an expected sample count for a rectangular footprint under a uniform subpixel phase. Actual samples on near-horizontal ridges are strongly correlated. At 1080p both dimensions double. Use the exact mask to decide. A 1 km region smaller than a pixel still needs its native cells if one sample intersects it.

I would retain 12 km keys only for indexing and scheduling. Split them into 1,024 m or smaller demand regions when masks are sparse. A single occupied branch should request its own 64 m control path and true stencil dependencies. Allocating a dense 1 km copy of every old halo would recreate the same inefficiency. Compare rates of unique geology, drainage, habitat and lighting requests per accepted sample.

### A regional ceiling computable before drainage

Use the six broad noise fields in [province_interval](../world/src/earth.rs). For a rectangle of raw controls with half-widths dx,dz, compute du = |a|dx + |b|dz and dv = |a|dz + |b|dx using the seed rotation in that function. The y half-width in its transformed coordinates is dy = 0.14 times the original half-width. From the smoothstep derivative bound of three per unit input coordinate, conservative absolute error bounds about the center are

    shelf     3 (du/238 + dy/170 + dv/217)
    belt      3 (dx/95  + dy/112 + dz/113)
    warp      3 (du/36  + dy/61  + dv/29)
    arc       3 ((du + 14 error_warp)/34 + dy/40 + dv/93)
    plate     3 (du/390 + dy/155 + dv/540)
    craton    3 (du/815 + dy/210 + dv/920).

Intersect with the source range and use the smallest possible absolute arc for the folded crest. Reuse the upper expression for platform, tectonic activity, uplift and spectrum, including the positive shoulder bound. Carry explicit outward arithmetic error for the actual f64 evaluator, especially near lattice transitions. For tighter bounds, split transformed boxes at noise lattice walls. On one smoothstep lattice cell the function is multi-affine in the three eased coordinates. Its extrema over the enclosing rectangle are attained at the eight corners of that rectangle. This costs more but may buy many skipped drainage tiles. No derivative test is required for the expensive late erosion terms when proving the initial saturation branch itself.

Bound all relevant raw knots including the one-knot horizontal foundation halo. Let c be the first nonnegative raw layer guaranteed to take the saturated-air branch throughout the region, using the strict 64y + 90 > air_limit test and the separate upper guard. At a foundation layer y ≥ c + 1 the axial stencil uses saturated or guard knots throughout. Rooting only decreases their value. The quarter ceiling then proves air. Include horizontal tile endpoints, vertical boundary ownership and any overhanging crowns before projecting this ceiling. Treat explicit edits, wave peaks and moving bodies independently so that one tall placed object does not force a planet-wide ceiling.

The bound can be loose or useless over a large folded range. The constant positive allowance in air_limit already includes 420 m before broad noise. The 128 m table is deliberately more optimistic. Measure actual retained interval lengths and their distribution. Even a perfect ceiling cannot eliminate accesses to genuinely intersected terrain.

### Order and cost control

Process the nearest unresolved intervals first. Front-to-back completion of a native hit can remove all strictly later intervals for that sample. A proven ocean crossing bounds primary dry visibility but does not eliminate transmitted terrain or earlier rock. The old 4,320-cell underwater allowance measures path length. Converting it to depth with the original |dir.y| assumes a straight Y coordinate. Use the radial path's endpoint and minimum instead. Near tangency it may leave the water again. If a wet interval is interrupted, integrate the actual attenuation along that interval under the declared optical model.

For sparse source work, group by true drainage dependency and preserve progress per ray. A single [drainage lookup](../world/src/drainage.rs) can cause a 128² cut table to be built. Record how many of those builds are caused by one-pixel islands and how often they are repeated. Delay atmosphere, material and lighting expansion until a winner requires it. A missing dependency is pending. Under pressure, process a smaller batch and resume exactly.

## 6. What changes at 960 m/s?

At 30 and 60 Hz a level jet translates by 32 and 16 m, or 512 and 256 native cells per frame. It crosses fifteen 64 m intervals per second and takes 12.8 seconds to cross a whole page. Those figures underestimate the motion of the visible footprint during a bank.

In the camera-centered chart, for fixed H, d and t, pure XZ motion translates the entire sample path by **exactly** the same XZ displacement. The altitude polynomial and all turn times are unchanged. Cache the shell intervals and azimuth masks keyed by actual quantized directions and height. Shift the spatial demand, then intersect it with the new source bounds. A previous proof covering the swept tube of paths is reusable while its versions and containment hold. The previous cell hit is only a candidate until earlier space is proved empty.

This simplification is also the moving chart's limitation. For an offset r along the track, the implied ground arc changes at 1 / sqrt(1−r²/R²) times the projected translation speed. At 550 and 770 km this differs from a rigid along-track interpretation by about 3.60 and 7.09 m/s respectively. The effect is smooth, and can still matter for geospatial consistency. Camera snap thresholds, stale content and different lighting halos can cause much sharper visible jumps and require separate tests.

With angular speed ω, the swept lateral motion at distance s is at most s|ω|Δt for small rotations, in addition to translation. A one-degree-per-second turn at 550 km moves the sight line about 320 m per 30 Hz frame. A 10°/s bank can move a distant ray kilometres between frames. Altitude and pitch changes near tangency cause a further problem. Implicit differentiation of Y(s) = b introduces 1/Y′(s), which diverges at the turn. Never predict horizon entry from a single linearized hit displacement there.

For a measured end-to-end request latency τ, prefetch swept ray envelopes covering possible eye translation and rotation over τ. At τ = 100 ms, 960 m/s gives 96 m of translation. At 1°/s and 550 km, rotation adds up to about 960 m. Intersect that conservative tube with both sides of the shell. Under rapid turns prefer coarse regional proof data and already known dependencies over speculative dense builds. Cancel outdated camera demand independently of immutable cached world content. Exact cold readiness and a bounded frame time cannot both be promised for arbitrary unannounced turns.

## 7. Smallest credible implementation sequence

### Independent oracle

Begin with a tiny collection of explicitly occupied cells in otherwise known air. Place some cells hundreds of kilometres from the origin. For each occupied cell independently intersect its X and Z slabs with the path using rational numbers. Its vertical interval is the region inside its outer sphere and outside its inner sphere. Compute those intersections as algebraic endpoints

    (−2ρv ± sqrt(4ρ²v² − D(4ρ² − B²))) / (2D).

Reject negative discriminants, preserve exact tangencies and retain both possible time intervals. Use arbitrary-precision integers. Isolate nonrational roots between dyadics by integer square root of the discriminant multiplied by 2^(2k), increasing k until the endpoints separate. Resolve exact equality first. A rational equals a radical expression only for a perfect-square discriminant. Two Y events in the same chart can coincide only for the same positive wall radius, with the same branch or a zero discriminant. This guarantees termination even on ties. Choose the earliest positive-length occupied interval with the prescribed forward owner. Include an entry at the exact query limit by testing its forward continuation before clipping.

This reference needs no stepping, skip classification or page order. Compare it to a second scalar implementation merging single-cell crossings before adding any empty-box logic. For actual Earth samples, enumerate cells along selected shell intervals with that scalar walker and query the existing CPU source, vegetation and edit rules. For long expensive rays choose a small stratified subset and supplement it with exact far-window fixtures whose preceding air is independently specified. Report the distinction.

### Falsification fixtures

* A descending hit, a miss, a crest on ascent after clearing the sea, a minimum exactly on a boundary, and a minimum just to either side. A small synthetic radius allows hand-constructed rational tangencies. For instance, ρ = 5 and d = (3,−4,0) give a minimum radius of 3. For an odd half-cell boundary in a dedicated fixture, use a half-integer synthetic eye radius or a displaced synthetic wall. Keep production-radius tests separate.
* Horizontal and vertical directions, zero components, tiny nonzero components, two-axis and three-axis ties, reverse travel, a turn on a page boundary, a cell spanning the turn, and an edit covering only the second intersection.
* Negative absolute coordinates, large translated eye origins, crossed XZ page corners and the same path divided into random proof boxes. Change queue order, residency and workgroup size. The winner and its face must remain identical.
* A shallow trough, a wave crest hiding a distant ridge, an interrupted wet path near the minimum, a cut tree, a placed one-cell post, a cave mouth, the runway and a vehicle crossing the same depth.

### Integration gates

1. Extend the methodology of [flight_crossings.rs](../renderer/tests/flight_crossings.rs) with a separate four-limb curved predicate kernel. Compare signs, winning event, branch, counts, tie mask and face before compiling the full terrain trace. Introduce the modular version and Q7 filter one at a time. Count full-width fallbacks and tail latency.
2. Record demand with only the direction buffer, edit bounds and analytical shells. Compare exact demanded pixel masks to exhaustive ray-versus-node checks in a small window. Report retained 12 km keys, 1 km regions, individual 64 m tiles and distinct drainage dependencies. Add the regional ceiling and compare again. A useful result is fewer paid source dependencies, even if almost every large page still has a survivor.
3. Integrate one bounded scene with the unchanged seeded Earth classifier. Use paged and unpaged storage with identical optical paths and identical lighting support. The existing flat survey reports matching primary records with residual RGB discrepancies on seam and coast. Geometry equality alone cannot close that issue. Add captures with forced boundary crossings and fixed versions of weather, sun and plant state.
4. Run matched cold and warm routes at 6, 64, 128, 256 km and the computed horizon. Include 16 and 32 m translations, climb, descent, slow roll, abrupt heading change and a grazing turn. Retain per-frame masks, rank differences, peak bytes, unique geological and shading jobs, CPU/GPU timings and p50/p95/p99 intervals. Report 540p and 1080p separately. Match every sample to the declared reference. Treat any unexplained change of native owner, side, material or interval order as a failure.

The first investment should be the independent intersection oracle and the demand recorder. They test the two central risks independently. One establishes whether curved traversal is exact on the existing lattice. The other establishes whether an exact curved view can avoid enough cold work to justify deeper integration.

## 8. First prototype and decision thresholds

| Path | Likely limiting work | Measurement that could disprove it |
|---|---|---|
| Cold sparse flight | Raw Earth knots, independent drainage builds, broad support paths and lighting halos for scattered surviving samples | Count the dependency union and replay it with no shading. If generation is cheap, inspect queue synchronization, uploads and repeated work. |
| Warm sparse flight | Directory misses, irregular reads, low lane utilization on the grazing rows and repeated queue launches | Compare identical prepopulated queries with a compact contiguous recording of their data. Isolate horizon rows and record active lanes. |
| Warm local rendering | Native classification, plant and water traversal, shading, and extra wide crossing arithmetic on otherwise short coherent rays | Run matched hit-only and shaded passes. Compare direct and filtered predicates with all data resident and shared proofs enabled. |

**First prototype.** Record a single 960 × 540 cockpit view at 24 km altitude, a 32 m translated view, and a view rotated by one degree. Use their actual Q22 directions. Keep the same seed and capture a 6 km player-height control alongside them. Run the recorder at 256 km and at the computed horizon. Compare a whole-page selector, exact page masks, and masks plus 1,024 m subdivision and a regional ceiling. Collect source requests without constructing full pages. Separately compare isolated event records with the algebraic oracle. Time a representative batch of surviving source requests grouped by drainage domain, including halos, once the request counts justify it.

My proposed research gates are explicit so a negative result can end the experiment early. They are suggested thresholds, independent of any shipping target.

* **Correctness gate.** Zero missing reference intervals, wrong first hits, tie errors or page-order differences. Any failure blocks performance promotion.
* **Cold gate.** Seek at least a tenfold reduction in distinct raw evaluations versus whole-page generation for the same curved samples, with drainage, ecology and light work reported independently. If the unique dependency floor already exceeds one tenth of the baseline and equivalent evaluations cost the same, stop pursuing a tenfold gain from selection alone. If raw counts pass but drainage dominates measured batch time, prototype a smaller drainage dependency before expanding the renderer.
* **Motion gate.** Budget new work using measured sustainable throughput. At 30 Hz the sum of newly demanded bytes divided by sustained transfer rate must fit 33.3 ms, and independent generation demands must each fit their resource's measured budget after reserving warm frame work. Use 16.7 ms at 60 Hz. Failure even with ideal sharing and perfect pipelining calls for reducing the demand or cost per dependency. A pass earns an actual moving trial, since contention and latency can still fail it.
* **Local gate.** For the warm 6 km control, target less than 10% additional GPU time from crossing arithmetic at equal classifier inputs. Compare against the flat event implementation on a recorded operation stream to separate arithmetic overhead from genuine geometry changes. If the wide path exceeds that budget, specialize a verified local interval filter and retest before integrating more features.
