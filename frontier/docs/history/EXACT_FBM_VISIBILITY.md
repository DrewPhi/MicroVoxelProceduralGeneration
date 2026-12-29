> **Historical record.** For 6.8 development follow the [current guides](../../DOCUMENTATION.md). Commands and priorities below belong to this snapshot.

# Exact visibility in volumetric terrain

**MicroVoxel · A mathematical design study in ten phases**<br>
Native cells of 6.25 cm · 6 km rays · no terrain meshes or LODs

## The question

How little information must a renderer obtain to identify the first occupied cell on every camera ray, even when a terrain artist changes the underlying 3D noise?

The useful unit of work is a **certificate**. A certificate gives a checkable reason why a set of native cells is empty, solid, or in need of further examination. The output always refers to the same native lattice. A certificate can span a mountain valley or a single cell.

## Principal results

1. **Tight information bound.** In a point-query model with known coordinatewise Lipschitz bounds, the smallest possible proof of a miss is an interval cover. A median search discovers a proof using $O(k[1+\log(n/k)])$ queries when the smallest proof has size $k$ among $n$ visited cells. The search need not know $k$.
2. **Exact local jump.** With nonnegative one-sided growth bounds, the furthest certifiable cell along a ray follows from a monotone sum of three integer crossing counts. A straight-line relaxation brackets the answer. This gives an optimal target for the current weighted-box heuristic.
3. **Shared visibility.** A tile of rays inside one affine envelope admits a four-corner bound per depth plane, including the native quantization margin. A finite partition grammar admits an exact best decomposition under additive costs.
4. **Limits.** A general Lipschitz oracle can force linear work per ray. A finite seeded generator supplies more information. No universal factor separating 2D and 3D follows. The largest open question is how often inexpensive certificates succeed on real camera paths.

## Scope

Phases 1–3 define the problem, cost and lower bounds. Phases 4–6 derive certificates for fields, rays and images. Phases 7–10 handle changes of basis, decisions, memory and time. The final pages give a candidate solver, worked examples and falsifiable predictions.

This is a derivation, with no new renderer or performance measurements. Prior measurements are identified explicitly. Optimality statements always specify the information and cost model.

\newpage

# 1. What a correct answer means

Let $h=1/16$ metre. Translate the coordinate origin so that native centres lie in $\Lambda=h\mathbb Z^3$. At centre $x$, occupancy is $[F(x)>0]$. An explicit edit overrides this rule. Zero is air. The geometric primitive is the axis-aligned cube of side $h$ about its centre.

For a unit direction $d$, set $r(t)=o+td$, $0\le t\le D=6000$ m. Order the cells along the ray by entry time. Use forward ownership at boundaries, equivalent to the cell approached from immediately larger $t$. A zero component lying on a grid plane uses a fixed half-open convention. Advance all tied axes together, ignoring cells touched only at isolated corners. Include an entry exactly at $D$. A hit at the origin has a distinguished inside flag.

Write $(x_i,t_i)$ for this sequence, indexed from 1. The task is

$$
j=\min\{i:F(x_i)>0\}, \qquad
\text{output } (x_j,t_j,\text{entry face}) \text{ or miss}.
$$

Use the first crossed axis in X, Y, Z order for shading a tie. The entry face must be independent of the size of any skipped box. Material and lighting are separate queries after geometric visibility.

## The object being proved

A hit proof consists of air on $[1,j-1]$ and solidity at $j$. A miss needs air on $[1,n]$. This is sufficient by the definition of minimum. It is necessary in the logical sense that any two fields consistent with the proof must agree on those predicates. They may disagree everywhere behind the hit.

A zero of $F(r(t))$ is neither required nor sufficient. A ray can pass through a corner of a cube with a positive centre while every continuous point on the ray has negative density. A thin continuous positive layer can also lie entirely between lattice centres. All continuous enclosures below include centre displacement.

## Arithmetic contract

Take input cameras, seeds and parameters to have specified finite representations. Either define a canonical finite evaluator, including rounding, or require a terminating exact sign predicate. Enclosures must contain its result, including any evaluation error. A mathematical real-valued function alone does not supply a terminating equality test. In particular, interval refinement can run forever on zero.

For a rational unnormalized direction $v$, compare crossing parameters as fractions. Clip a parameter $a/b$ using $a^2\lVert v\rVert^2\le D^2 b^2$ with adequate precision. The current viewer uses a snapped camera, quantized directions and floating range clipping. A theorem about ideal comparisons does not certify that implementation at the range boundary.

\newpage

# 2. Cost, constraints and the meaning of optimal

Let $P$ be pixel count, $K$ octave count, $N=D/h$, $M$ the persistent memory limit, $H$ hardware, and $\theta$ the field recipe. Let a trace $\omega$ contain the camera sequence, edits, cold start and residency state. A policy $\pi$ selects actions using information already acquired.

## Three separate objectives

**Information.** Count point, interval, derivative and cache queries separately. Charging a point and a bound the same is valid only in a model that says so.

**Work.** Account for arithmetic, bytes transferred at each memory level, synchronization, active lanes and serial dependencies. For a batch with resource demands $W_j$, peak rates $R_j$ and minimum dependency time $S$, an optimistic lower bound is

$$
T \ge \max\{S,\max_j W_j/R_j\}.
$$

This follows since every resource must finish its own work and each dependent chain runs in order. The bound presumes correctly counted demands. Summing the ratios assumes no overlap. Neither expression generally predicts a GPU time. For example, 32 rays needing one expensive operation each can use one shared instruction issue if aligned, or many issues if they reach it in different iterations.

**Latency.** For a session of $L$ frames let $T_i$ include stalls and updates on the critical path. Let $T_0$ be separate startup cost. One design objective is

$$
\min_{\pi}\ \sup_{\nu\in\mathcal D}
\mathbb E_{\nu}\left[
T_0/L+L^{-1}\sum_{i=1}^L T_i
+\eta\,L^{-1}\sum_{i=1}^L(T_i-\tau)_+
\right].
$$

Here $(z)_+=\max(0,z)$, $\tau$ is a frame budget, $\eta$ sets hitch aversion, and $\mathcal D$ is a declared collection of distributions over hardware, fields and sessions. Enforce exact answers, $M$, and a separate update deadline as hard constraints. Also report high-percentile latency, since equal average excess can hide different tails.

## How to avoid an empty optimization

Unbounded preprocessing can tabulate finite cameras. Unlimited memory can tabulate the active world. An unrestricted artist could choose constant air if only speed matters. Bound preprocessing, cache space, recipe complexity and scene classes. Preserve a set of approved worlds independently of rendering cost. Give hardware classes explicit weights or normalize by their own reference time. No unique winning policy follows until these choices are fixed.

\newpage

# 3. Lower bounds and the price of ignorance

## Native traversal

Axis $a$ crosses at most $1+D|d_a|/h$ planes. Simultaneous crossings only reduce cell count. Hence

$$
n \le 4+N\lVert d\rVert_1 \le 4+\sqrt{3}N.
$$

Here $N=96{,}000$. A per-cell evaluator costing $O(K)$ gives an $O(PNK)$ work upper bound when each octave costs constant work. An explicit fixed-width image costs $\Omega(P)$ word writes. These bounds leave a large gap.

## An adversary with bounded slopes

Give the renderer only point access to a field with Lipschitz constant $L>0$. Start with constant $-\epsilon$. At one candidate centre $x_i$ change the field to

$$
F_i(x)=-\epsilon+\max(0,2\epsilon-L\lVert x-x_i\rVert_2).
$$

Take $0<\epsilon<Lh/4$. The supports of the changes are disjoint balls of radius $2\epsilon/L<h/2$. Each field satisfies the slope bound. Only centre $i$ changes sign. Every point query, even off the ray, can exclude at most one of these alternatives on the constant-air transcript. A correct miss needs at least $n$ queries. Native traversal therefore has optimal worst-case order in this oracle model.

For many rays the same argument counts **distinct** candidate centres $U$ in their union, giving $\Omega(U)$, with one possible bump at a time. Coincident rays refute a general $Pn$ lower bound. Even two disjoint rays need not have independent information if the generator ties them together.

## Where this does and does not transfer

Independent fine-scale control coefficients can realize a related hard class. Use disjoint compactly supported 3D basis functions centred on selected cells with independent signs. Reading a coefficient reveals one choice. The same adversary applies to the unindexed coefficient array. This construction requires the stated degrees of freedom and support.

A supplied short seed, fixed hash and known analytic extension can rule out these alternatives. The proof gives no linear lower bound for that subclass. A prebuilt occupancy index changes the oracle again. The lower bound is a warning against assuming any bounded slope makes a 6 km miss cheap.

**Opposite example.** A uniform strictly negative upper bound proves a whole frame empty in one test plus image writes. Both extremes fit broad regularity assumptions. Average-case claims need a distribution or a geometric promise.


\newpage

# 4. A field family that survives aesthetic changes

Use finite, fBM-style 3D sums with optional nonlinearities

$$
F(x)=B(x)+\sum_{i=1}^{K}a_i(x)\,\psi_i\big(\phi_i(A_i x+w_i(x)+b_i)\big).
$$

All terrain noise is volumetric. $B$ may include a vertical trend. $A_i$ allows nonintegral frequencies, rotations and anisotropy. $\psi_i$ permits ridging. $w_i$ is a warp and $a_i$ may include a previously bounded field. Require an acyclic expression, a native sign contract and finite computable enclosures on compact regions. This is a procedural family, with no Gaussian or statistical independence assumption.

## Composition rules

On a convex region $R$ let $|a|\le A$, $|\psi\circ\phi|\le V$ over the transformed domain, and denote compatible Lipschitz bounds by $L$. For $g=a\,\psi(\phi(Mx+w+b))$,

$$
|g|\le AV,\qquad
L_g\le V L_a+A L_\psi L_\phi(\lVert M\rVert+L_w).
$$

Subtract two products, add and subtract the cross term and apply the triangle inequality. The same argument gives coordinate bounds by bounding the variation along each axis. Ridges using absolute value preserve a Lipschitz bound even at a crease. Products of recursive amplitudes require carrying both magnitude and variation. For a smooth composition $f\circ u$, twice applying the chain rule gives

$$
H_{f\circ u}\le H_f\lVert Du\rVert^2+L_f H_u
$$

with supremum operator norms on a valid region. Never apply a Hessian bound across an unhandled derivative jump.

## What the active terrain gives us

The current field uses integer centres in cell units. Its 64 m knot field and seven fine octaves use nested piecewise affine interpolation. At level $k$ the noise contribution lies in $[-2^k A_k,2^k(A_k-1)]$, with $A_{9,8}=32$, $A_{7,6,5}=16$, $A_{4,3}=8$. Consequently

$$
-\!28{,}352\le R_{\rm fine}\le28{,}352-\sum_{k=3}^9 2^k=27{,}336.
$$

The current symmetric bound leaves 1,016 units unused on the air side. Using the asymmetric upper tail is a **free mathematical tightening** for this recipe. Keep the lower tail for solid proofs. The conversion $1{,}016/192=5.29$ cells describes the vertical trend alone, not a guaranteed increase in travel. More general basis functions must provide their own ranges.

\newpage

# 4 continued. A bound that adapts to scale

Suppose at a point $x$ each term $g_i$ is known and has upper range $U_i$ and slope $L_i$ on a proposed neighbourhood. For displacement at most $r$,

$$
F(y)\le B(x)+L_Br+\sum_i\min\{U_i,g_i(x)+L_i r\}.
$$

The proof applies both valid upper bounds to the same summand. A term that has not been sampled can use $U_i$ alone. Lower bounds follow by negating the field. If an amplitude varies over the region its range must be included. For native queries use radii that contain the actual centres.

**Maximal isotropic radius from these data.** For fixed bounds the right side is nondecreasing, piecewise linear and concave. Sort the breakpoints $(U_i-g_i(x))/L_i$ for positive $L_i$. Begin with the sum of slopes. At each breakpoint remove that term's slope. Solve one linear inequality on the interval containing the zero, or reach the validity boundary. This costs $O(K\log K)$ comparisons and a linear scan. Coincident breakpoints can be grouped. A zero slope and a nonpositive upper bound permit the rest of that region.

Under independent scalar range and slope constraints the bound at a chosen target is tight. Each term can attain its capped cone, satisfying its value at $x$, and all cones can peak together. A shared hash, known derivative signs or cross-term cancellation may permit stronger conclusions.

## Why the high frequencies need special treatment

For bounded base noise and geometric amplitudes $a_i=a_0\,2^{-Hi}$, frequencies $\lambda_i=\lambda_0 2^i$ and $0<H<1$, the worst-case variation is at most

$$
a_0\sum_{i=0}^{K-1}2^{-Hi}\min(2,L\lambda_0 2^i r).
$$

Split at the last $i$ with $L\lambda_0 2^i r\le 2$. Earlier terms sum as a growing geometric series of ratio $2^{1-H}$, later terms as a decreasing series of ratio $2^{-H}$. For $0<L\lambda_0 r\le 1$ the total is $O_H(a_0(L\lambda_0 r)^H)$ uniformly in $K$. If all terms are earlier the same bound follows by extending that partial sum to the split.

A single global slope bound instead grows as $2^{(1-H)K}$. The capped bound avoids paying that slope across the whole valley. This is a reason to keep octave ranges available even for perfectly smooth noise. It is a bound on variation, with no implied ray-count guarantee.

\newpage

# 5. Single rays as ordered metric spaces

Fix a finite native sequence of distinct centres $x_1,\ldots,x_n$. Suppose the only allowed queries reveal exact values $f_i$ on this sequence and the only prior information is

$$
|f_i-f_j|\le \sum_{a=1}^3 L_a|x_{ia}-x_{ja}|,\qquad L_a>0.
$$

Bounds are uniform over the region considered. A straight ray never reverses on any axis. Thus if $s_i=\sum_a L_a|x_{ia}-x_{1a}|$, the right side equals $|s_i-s_j|$. This works through simultaneous crossings and unequal weights. It eliminates two dimensions from this **information problem**.

## Theorem 1. Exact data-dependent certificate

For a nonempty set $S$ of sampled indices the greatest compatible value at $i$ is

$$
u_i=\min_{j\in S}(f_j+|s_i-s_j|).
$$

Each observation supplies the corresponding upper bound. The minimum of these cones is itself 1-Lipschitz in $s$ and agrees with every observation by consistency. It is therefore an admissible completion. The lower envelope is $\ell_i=\max_{j\in S}(f_j-|s_i-s_j|)$ by negation. Extending those cones in the original weighted spatial metric also works. This is the extremal Lipschitz extension argument [1].

A nonpositive query $j$ certifies exactly the interval

$$
I_j=\{i:|s_i-s_j|\le -f_j\}.
$$

A union of the sampled intervals covers all cells **if and only if** the transcript proves a miss. If one index remains uncovered, $u$ is positive there. No other inference from just this information can prove a miss. For a hit at $m$, require the air prefix and $\ell_m>0$. The latter is strict. It can be supplied by a single positive query, potentially behind $m$.

## Computing the smallest proof with hindsight

Given the true values, repeatedly choose the interval covering the first uncovered index that reaches furthest right. Replacing the interval covering that index in any optimal completion cannot lose later coverage. Induction proves minimum cardinality. For a hit, cover the air prefix then add one positive witness. No positive witness also covers an air index by the upper-cone rule. The hit itself always suffices.

This offline proof size $k$ lower-bounds every correct online algorithm's point queries on the instance. Computing all intervals by sampling the world would already spend $n$ queries. The next result bridges that gap.

\newpage

# 5 continued. An online guarantee

## Theorem 2. Median subdivision competes with hindsight

On each consecutive block $[a,b]$, use up to three probes. Query the centres immediately below and above the **metric midpoint** $(s_a+s_b)/2$ within the block, taking one probe on equality. Stop if a sampled cone certifies the entire block as air. Otherwise query the median **index** for balance and search the two index halves in front-to-back order, handling the known median between them. Cache each observation. Stop at the first positive value whose predecessors have been cleared. No monotonicity of density is assumed.

With $k$ the smallest proof from Theorem 1, the query count is

$$
Q=O\big(k(1+\log_2(n/k))\big),\qquad Q\le n.
$$

**Proof.** Partition the air prefix into at most $k$ consecutive runs assigned to the offline greedy witnesses. Each witness covers its whole run. Suppose a tested block lies inside one run whose assigned witness $j$ lies strictly left of the block. Take the probe $m$ at or immediately below the metric midpoint. Then

$$
f_m\le f_j+s_m-s_j\le -(s_b-s_m),
\qquad s_m-s_a\le s_b-s_m.
$$

The first inequality uses Lipschitz continuity, the second uses coverage of $b$ by $j$. Thus the cone at $m$ covers both ends and everything between. For a right witness use the probe at or above the midpoint. This is why measuring distance and balancing by index play different roles.


At any depth, a block that still splits must contain a run boundary, its assigned witness, or the first hit. There are at most $2k+1$ such disjoint blocks. Blocks wholly behind the hit are never searched. The next level tests at most twice that many children. At depth $d$ there are also at most $2^d$ nodes. Summing $3\min(2^d,4k+2)$ over the balanced tree of height at most $\lceil\log_2 n\rceil+1$ gives the claim. Memoization yields the $n$ cap.

**Cost caveat.** This counts oracle queries. Locating medians and tracking certificates cost additional work. A full list of centres takes linear time to materialize. The next page avoids that requirement.


\newpage

# 5 continued. The longest locally provable jump

## Accessing a ray without enumerating its cells

Each moving axis generates an arithmetic progression of crossing times. Merge the three lists conceptually, keeping duplicates at ties. At every event use the cell **after all axes tied there**. Repeating this cell changes no first hit or minimum cover. Add the initial cell. Zero gaps now give a pseudometric and agree in value. The argument above still holds. If a midpoint lies on a plateau use any one representative in the block.

To select an event of rank $m$, binary search each list for its earliest event whose combined count of events at or before it reaches $m$. Take the earliest successful candidate. Counting uses three clamped floor expressions. At least one list contains the desired event. Cost is $O(\log n)$ fixed-width operations with exact comparisons. Similarly search by the cumulative weighted count $s(t)$ to bracket a metric midpoint. The previous distinct event gives the predecessor if needed, with endpoints clamped to the block. A tie gives at most three copies. This turns Theorem 2 into a work bound with a logarithmic access factor when testing only the probes of each block and caching by index. It may still lose to sequential traversal.

## Theorem 3. Optimal forward skip from one growth bound

Suppose the known upper bound at the current centre is $-B\le0$. Inside a forward validity box, density can increase by at most $g_a\ge0$ per native step along travel axis $a$. Define

$$
m_a(t)=\#\{\text{axis }a\text{ crossings since the current cell through }t\},
\qquad G(t)=\sum_a g_a m_a(t).
$$

Until leaving the box, every cell with $G(t)\le B$ is air by telescoping. The first event with $G>B$ is the earliest possible solid cell, because the affine completion $-B+\sum g_a m_a$ on the forward lattice satisfies all the supplied constraints. Thus this exact prefix is optimal given only that bound and those increments. A richer oracle can do better.

The counts are monotone. Find the first violation by binary searching each progression as above, or use the following bracket. From the current ray position, $m_a(t)=\lfloor b_a+v_at\rfloor$ for $b_a\in[0,1)$ and $v_a=|d_a|/h$ with local time reset to zero. Put $C=\sum g_a b_a$, $V=\sum g_a v_a$, $S=\sum g_a$. Then

$$
C+Vt-S\le G(t)\le C+Vt.
$$

For $V>0$ search only between $(B-C)/V$ and $(B-C+S)/V$, clamped to the valid interval, allowing equality at the far end. For $V=0$ the box is clear. A floating prediction always needs an exact check.

\newpage

# 6. Sharing one proof across many pixels

For a pinhole camera use **axial depth** $z$ rather than normalized distance along the ray. With orthonormal forward, right and up vectors $f,r,u$, the world point is

$$
x(z,p,q)=o+z(f+pr+qu).
$$

A pixel rectangle in $(p,q)$ and $z\in[z_0,z_1]$ sweeps a truncated pyramid. Include the centre displacement box $[-h/2,h/2]^3$ and any camera or direction uncertainty. For quantized rays one can instead enclose their actual slope extrema. The $D$-metre limit is radial. Proving extra space empty is safe. Only use hit candidates inside each pixel's own limit.

## Theorem 4. Eight corners for an affine envelope

Suppose $F(x)\le a^\top x+b+E$ holds throughout that expanded domain. Let $c=a^\top o+b+E+(h/2)\lVert a\rVert_1$ and $m=\max_{p,q} a^\top(f+pr+qu)$ over the four corner slopes. Then the entire beam segment is air if

$$
c+\max(z_0m,z_1m)\le0.
$$

At fixed nonnegative depth the maximum is attained at a rectangle corner. In depth the resulting expression is linear. The displacement cube contributes its support function. This is the exact maximum of that upper plane over the relaxed region. Actual nearest centres can be a smaller set. For $m>0$ the certified front extends through $-c/m$ if the near plane is clear under this relaxation. For $m\le0$ check the near plane.

**Example.** With $F=y_{\rm ground}-y$ and $a=(0,-1,0)$, a whole sky tile rising from 10 m above the ground clears in one test. If even the lowest corner descends at 0.01 m per axial metre, the common air prefix reaches $(10-0.03125)/0.01=996.875$ m under the relaxed bound. The other rays may clear farther after subdivision.

## Cost and failure mode

If a shared test costs $c_b$ and fully replaces $m_p$ identical tests costing $c_r$ each with probability $p_b$, try it first when $c_b<p_b m_p c_r$ under that two-outcome additive model. For a lane group issued as one instruction, replace the sum with actual avoidable group cost. Rays that diverge at a silhouette may share little. A near occluder in one corner must never declare the whole tile occluded.

\newpage

# 6 continued. Optimal decomposition and scaling

## A finite decision grammar

A state $S$ contains a pixel rectangle, a depth interval, all active ray prefixes, available enclosures and the relevant cache state. Legal moves include one shared test, splitting pixels, splitting depth, resolving a batch of octaves, or tracing the remaining native intervals. A depth split resolves the near child first and sends only rays still missing to the far child.

For a fixed deterministic instance with outcomes known in hindsight, additive costs, disjoint child obligations and no cross-child resource effects, the minimum proof cost is

$$
J(S)=\min_{a\in A(S)}\left(c(S,a)+\sum_{S'\in C(S,a)}J(S')\right).
$$

Terminal proofs cost zero after their tests are charged. Require every action to reduce a finite rank, for example the remaining tree budget or number of undecided native predicates plus unused tests. Induction on rank proves optimality. If the near child affects later costs, its output must be passed to the continuation. When siblings share a cache, independent scalar child minima generally fail. Carry the full joint state instead. Phase 8 handles unknown outcomes.

**Why the largest jump can lose.** A test clearing eight cells for cost 10 loses to two four-cell proofs costing 2 each. Theorem 3 solves maximal length from given information. Choosing which information to buy is a different problem.

## What would justify near-linear expected image work?

Suppose a balanced binary depth tree over $n$ cells uses constant-cost node tests. At level $d$, assume every potential node has unconditional probability at most $C2^{-\beta d}$ of being reached and split. Equivalently one can require this bound on the average node probability. Independence is unnecessary. Expected split count is at most

$$
C\sum_{d=0}^{\lceil\log_2 n\rceil}2^{(1-\beta)d}.
$$

Each split accounts for at most two child visits. Work per ray is therefore $O(1)$ for $\beta>1$, $O(\log n)$ for $\beta=1$ and $O(n^{1-\beta})$ for $0\le\beta<1$, with constants uniform in $n$. Multiply by $P$ for independent scheduling, then add construction, access and output costs.

If a hit always needs one root-to-leaf chain, the first regime cannot hold uniformly on such rays. An analytical hit proof or a different cost model is needed. These are **conditional rates**, not a distribution inferred from a fractal exponent. The level-wise split histogram is a direct way to test the premise later.


\newpage

# 6 continued. Relating roughness to work

The split histogram can itself be bounded for a specified ensemble. Here is one route that does not assume independent samples or flat terrain. Fix a physical ray segment and refine $h$. Consider the full binary index tree on its centres. Use a field with a known modulus on these centres,

$$
|F(x)-F(y)|\le K_0\lVert x-y\rVert^H,\qquad 0<H\le1.
$$

Phase 4 provides such a constant for a geometric spectrum with $H<1$ under its stated bounds. For $H=1$ assume a uniform slope bound separately. Hold physical length fixed, take $nh\le C_D$ uniformly and assume $K_0$ does not grow during refinement.

## Theorem 5. A conditional expected query rate

For any predetermined node anchor $x$ on the ray assume a small-margin bound

$$
\Pr(|F(x)|\le u)\le A u^\alpha,\qquad \alpha>0.
$$

The probability is over worlds for fixed rays, or conditional on the ray geometry. It suffices that the bound holds at all the geometrically selected anchors before inspecting values. For example, an independent additive vertical bias in density units with probability density bounded by $b$ gives $\alpha=1$, $A=2b$ by conditioning on everything else. A finite seed ensemble with an atom at zero need not satisfy this promise.

**Proof.** At depth $d$ the number of centres in a block is at most $\lceil n/2^d\rceil$. Successive centres differ by at most $\sqrt{3}h$, so every centre lies within $R_d=\sqrt{3}C_D\,2^{-d}$ of any anchor in the block. Test one anchor. If its value exceeds $K_0 R_d^H$ the entire block is solid. If it is at most $-K_0R_d^H$ the block is air. Only an anchor within this margin can cause a split. The unconditional probability of splitting is at most $A K_0^\alpha R_d^{H\alpha}$. Apply the preceding sum with $\beta=H\alpha$.

For bounded marginal density, $H=1$ gives $O(\log n)$ expected point queries and $H=1/2$ gives $O(\sqrt n)$. A full point query may cost $K$ octave evaluations. The bound is an upper bound for one particular test. It ignores first-hit pruning and inter-ray sharing. It gives no lower bound from roughness alone.

**Design implication.** Estimate both the variation at each scale and how often the field lies near zero. Either improving the envelope or reducing the mass near the classification threshold can matter. If $D$ grows at fixed $h$, the constant $C_D$ grows too. This refinement theorem cannot predict the cost of doubling the horizon.

\newpage
# 7. Choosing a basis without locking in the art

## An affine enclosure for arbitrary smooth patches

On a convex patch containing the required centres, let $S$ be the resolved sum with Hessian norm at most $H$, and let $\rho$ bound the distance of every expanded point from anchor $x_0$. Suppose the omitted tail lies in $[l,u]$. Taylor's formula along the segment from the anchor gives

$$
F(x)\le S(x_0)+\nabla S(x_0)^\top(x-x_0)+H\rho^2/2+u.
$$

Integrating the directional second derivative with weight $1-t$ gives the factor $1/2$. The lower bound uses $-H\rho^2/2+l$. This supplies the envelope of Phase 6. Choose a smaller patch when the quadratic error dominates. If the tail dominates, evaluate another band. If the voxel displacement dominates, evaluate actual centres.

For a single ray write $S_{\rm lin}(r(t))=b+mt$. Quantization contributes $\delta=h\lVert\nabla S(x_0)\rVert_1/2$. The ambiguous continuous interval within the patch has length at most

$$
\frac{2\delta+H\rho^2+u-l}{|m|},\qquad m\ne0.
$$

This follows by subtracting the two threshold crossings of the parallel planes. If the ray starts in proven solid, return the **first actual cell** there after clearing earlier cells. The expression bounds only unresolved positions, not total traversal time. At grazing incidence $m=0$ use a constant test, a tighter model or subdivision. No division by a small slope is required for correctness.

## Which enclosures travel with each generator?

- **Current affine knots.** Use corners on conforming dyadic boxes up to 64 m and a signed tail. Above 64 m, combine child proofs or bound all participating knots. Easing at knots does not authorize sampling only a large box's corners.
- **Cubic or quintic interpolation.** For convex interpolation weights take the extrema of contributing controls. For signed weights use interval or polynomial bounds. In a Bernstein patch the nonnegative basis sums to one by the binomial theorem. Control minima and maxima enclose its range.
- **Rotations and warps.** Enclose the transformed patch, including voxel displacement, before choosing noise cells. A rotated cube can cross a lattice seam. Preserve common variable dependence when possible [2].
- **Creases, ridges and edits.** Partition, use slope bounds or enclose both branches. A native edit can invalidate a regional proof even when its volume is tiny.

\newpage

# 8. Which information should the renderer buy?

## A solvable special case

Suppose any successful test certifies the same terminal outcome and a failure only removes that test. Independent tests have costs $c_i>0$ and success probabilities $p_i$. Comparing $i,j$ with $j,i$ gives

$$
c_i+(1-p_i)c_j\le c_j+(1-p_j)c_i
\quad\Longleftrightarrow\quad p_i/c_i\ge p_j/c_j.
$$

Adjacent exchanges prove descending success probability per cost is optimal. Tests with zero success go last. Real octave evaluations change the residual, slope and later success probabilities. Applying this rule to correlated bands without checking the assumptions is unjustified.

## Exact bounded decision process

Let $b$ be a posterior over a finite collection of fields and camera traces, and $s$ the observable state, including measurements already bought, active lanes, resident certificates and remaining horizon. For a finite action set and a terminating decision graph the optimal expected additional cost satisfies

$$
V(s,b)=\min_{a}\left[c(s,b,a)+\sum_y
\Pr(y\mid s,b,a)V(s_{a,y},b_{a,y})\right].
$$

A terminal state has value zero only when all required answers are certified. An action resolving multiple child tasks puts the remaining tasks in the successor state. Induction over remaining decisions proves the recurrence, including randomized strategies since an average cannot beat the minimum. Use the worst feasible successor for an adversarial query game with a consistent remaining set. A fixed unknown distribution shared across time needs its own state. Taking a new worst distribution at every step solves a stronger adversary.

## Joint design with aesthetic constraints

Specify a feasible set of recipes by artist-approved scenes and measurable ranges of slope, curvature, overhang thickness, connected air volumes, elevation spectrum and detached mass. Include smooth, ridged and warped variants. Require every recipe to supply regional bounds and a canonical native evaluator. Optimize a shared policy with optional specializations over this set. Keep per-recipe performance as a vector alongside the aggregate objective. A rare expensive warp can otherwise disappear in a mean.

An exact decision table grows rapidly with fields, observations, lane masks and memory. Use small finite subproblems to bound a restricted policy's regret. For a candidate of cost $U$ and valid lower bound $L>0$ in the **same model**, $U/L$ upper-bounds its approximation factor. A gap between two implementations is no such guarantee.

\newpage

# 9. How much should be stored?

A 6 km radius sphere has continuous volume equivalent to roughly $3.71\times10^{15}$ native cells. One bit per cell already costs about 463 decimal TB, even before materials and edits. This is the cost of one explicit representation, not a lower bound for a seeded field. The present $225\times49\times225$ grid at four bytes per knot costs 9,922,500 bytes per copy.

## An optimal allocation for a restricted cache

For certificate $i$, let $q_i$ be the expected number of future actual reuses before eviction or invalidation, $d_i$ the time saved per use after lookup, $b_i$ the incremental build and maintenance cost, and $m_i$ its bytes. With independent benefits, value is $v_i=q_i d_i-b_i$. Skip nonpositive values. For a discrete byte budget $m$,

$$
K(i,m)=\max\{K(i-1,m),\,v_i+K(i-1,m-m_i)\}.
$$

Omit the second option when it does not fit. $K(0,m)=0$. Any solution either contains item $i$ or excludes it, proving the recurrence. It costs $O(n_c M)$ work for $n_c$ items with budget expressed in allocation units. A fractional relaxation sorts by $v_i/m_i$, giving an optimistic upper bound on savings. With a 10-unit budget and items $(m_i,v_i)=(6,9),(5,7),(5,7)$, integer density-greedy saves 9 while the optimum saves 14.

## Nested proofs and stream coverage

A parent that clears a whole region suppresses demand for its descendants. For an exclusive cut of a tree choose either the parent's value if it fits or the best allocation across children. Combine two children by maximizing $K_L(j)+K_R(m-j)$ over $0\le j\le m$. This is exact for disjoint additive workloads and mutually exclusive parent/descendant choices. Partially overlapping reuse needs conditional demand.

Let the active region have safe motion margin $R$, trigger replacement at $r<R$, maximum camera speed $v$, worst scheduling delay $\Delta$ and maximum preparation plus publication time $t_b$. A sufficient no-stall condition is

$$
v(\Delta+t_b)\le R-r.
$$

For the current trigger at 12 tiles and limit at 16, four 64 m tiles give nominal slack of 256 m. Reserve for grid quantization, secondary probes and frame overshoot when defining $R$ and $r$. An unbounded teleport voids the premise. Correct fallback must wait or query exact terrain directly. A missing tile is unknown.

\newpage

# 10. Incremental visibility under motion and edits

## Reuse the proof, then recompute the answer

A world-space air certificate remains true for any camera while its dependencies are unchanged. A new ray may reuse any part lying within its certified region. A previous pixel colour gives no proof. A previous hit cell provides a candidate upper distance only if it remains solid and the new ray actually intersects its native cube.

Suppose a continuous enclosure certifies $F\le-\mu$ on an old expanded beam and $F$ has Lipschitz constant $L$ throughout a tube connecting each new point to an old point. Let the density change there by at most $\epsilon$. For the same radial interval up to distance $D'$, camera displacement $\Delta o$, and angular change at most $\theta$ for each corresponding direction,

$$
\delta=\lVert\Delta o\rVert+2D'\sin(\theta/2),\qquad
\mu\ge L\delta+\epsilon
$$

suffices for air on the new expanded beam. This follows by pairing points at equal ray distance with equal cube offsets and applying the chord-length formula. Allow extra error for direction quantization. The result needs a bound on the **continuous expanded set**. A centre-only certificate does not justify this argument across a voxel boundary.

**Example.** A rotation of $0.1^\circ$ moves a point at 6 km by up to about 10.47 m, compared with 8.7 cm at 50 m. Translation adds separately. A single global tolerance wastes most near-camera reuse. Use depth slabs.

## Changes of topology

Store dependencies of each proof on the generator version, coefficient supports, material rules if relevant, and edit regions. Invalidate a proof if a dependency has changed unless a new bound preserves its margin. A removal cannot falsify air and an addition cannot falsify solidity. Removing a former first hit requires continuing the ray. Adding a solid before it requires revisiting the affected prefix. Updates must publish consistent snapshots.

## Bound on temporal work

With an index supporting query and invalidation costs $Q$ and $I$, let $A$ be the number of actual new tests, $c$ their maximum cost and $W$ the work of rechecking retained proofs. An explicit frame has work bounded above by $O(P+Q+I+W+cA)$ when these account for every stage. A tiny movement can uncover a full background through a near picket fence. A tiny edit near the eye can change every pixel. No bound depending only on displacement or edit volume is valid in general. Temporal reuse improves a distribution of workloads.


\newpage

# Worked examples and the resulting algorithm

## A skip the current kind of box can miss

Take a centre-start ray with velocities $(1,1/2,0)$ in cells per unit parameter, growth bounds $(2,5,0)$ and air budget $B=12$. The first crossing times and cumulative worst-case increases are

$$
\begin{array}{c|rrrrr}
t&0.5&1&1.5&2.5&3\\ \hline
(m_x,m_y)&(1,0)&(1,1)&(2,1)&(3,1)&(3,2)\\
G&2&7&9&11&16
\end{array}
$$

A proportional allocation with weights $(2,1)$ gives extents $(\lfloor24/9\rfloor,\lfloor12/9\rfloor)=(2,1)$. It stops before the cell entered at 2.5. The exact prefix clears that cell and resumes at 3. The bracket is $[8.5/4.5,15.5/4.5]$. This proves a longer possible skip. It pays only if the saved future work exceeds the cost of finding it.

## A short proof versus an expensive proof

For 1,025 equally spaced centres with unit slope bound and $f_i=-512$, querying the midpoint clears the entire ray. If $f_i=-0.25$, each cone covers only its centre and 1,025 queries are necessary in the point model. A procedural representation known to be constant clears either case immediately. The representation changes the information available.

## Candidate solver, in order

1. Establish a consistent scene version. Intersect the new beam with valid cached certificates. Use prior hits only as verified upper limits.
2. Apply an inexpensive regional bound to a common axial slab. When available, use the four-corner affine test. Clear shared air and limit each ray to its valid range.
3. For a mixed region choose a pixel split, depth split or tighter field bound. Charge actual group cost. Split early at silhouettes.
4. On an isolated ray try the asymmetric tail and a cheap forward box. Use the exact crossing-count bracket selectively where it promises a longer economical jump. Use analytical planes for transverse intervals and metric subdivision where the query model warrants it.
5. Resolve every remaining uncertainty with native sign tests in visibility order. Shade after traversal. Attach reusable world bounds and version dependencies to a bounded cache.

**Correctness invariant.** For every active ray, all discarded earlier cells have an air proof. A positive candidate eliminates only farther work. A hit is emitted only once its prefix is cleared. Each unresolved action consumes a finite test allowance or reduces undecided cells. With native fallback this terminates with the exact first cell. Certificates may omit irrelevant arithmetic at any range. No feature is removed on account of distance.

\newpage

# What we know and what remains open

## Results ranked by strength

- **Exact within an explicit oracle.** Extremal cones characterize all deductions from sampled values and coordinatewise slope bounds. The smallest proof is computable in hindsight. Median subdivision has a logarithmic competitive upper bound in query count. A matching logarithmic lower bound has not been shown here.
- **Exact within a local bound.** The crossing-count test gives the longest safe forward prefix using a single air margin and nonnegative axis increments. The affine beam maximum is exact over the stated expanded relaxation. Better data can improve either result.
- **Exact within a decision class.** Finite action trees and independent cache allocation have optimal recurrences. Their state spaces may be too large for real-time use.
- **Open.** Efficient near-optimal traversal for a known finite hash and arbitrary approved recipes, cross-ray sharing with nonadditive GPU execution, and a close bound on real frame time. No claim of novelty or universal optimality is intended.

## What performance parity would require

The existing [experiment report](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/1ef6b29/frontier/VOLUME_FBM.md) records stationary 720p medians of 57.01 ms for the volumetric experiment and 16.65 ms for the heightfield at the same pose in different worlds. Parity here requires removing about 70.8 percent of frame time. Under an illustrative additive model with 2 ms fixed, the remaining work must speed up by $55.01/14.65\approx3.75$. The 2 ms assumption is a sensitivity calculation, not a measured fixed cost.

A heightfield can be a special case of a density field. This gives no mandatory slowdown on that subclass and no proof that arbitrary overhangs can be equally cheap. A general-purpose solver can recognize easy cases. Whether a specific fBM ensemble has enough of them is an empirical question.

## The first measurements worth making later

1. Count boxes where the signed tail changes a decision. Count extra native cells cleared by the optimal-prefix bound and the work needed to find it.
2. Collect active lanes, distinct regional tests, split counts by depth and shared-prefix length. Compare valley, grazing ridge, cave mouth, sky and an edited cliff.
3. Compare small exact decision tables with a cheap policy under the same cost model. Include different octave spectra, rotated noise, ridges and warps. Measure cold build, invalidations and upload stalls separately.
4. Require the same native hit cell, entry face and range decision across all traversal paths. Include ties, zero density, axis-parallel rays, grid changes and range endpoints. Compare timing only after agreement.

\newpage

# Mathematical context and audit trail

## Background

[1] [Iosif Petrakis, McShane–Whitney extensions in constructive analysis](https://lmcs.episciences.org/6105/pdf). Extremal Lipschitz extensions justify the cone construction. Phase 5 gives the finite proof and applies it to the lattice sequence.

[2] [João L. D. Comba and Jorge Stolfi, Affine Arithmetic and its Applications to Computer Graphics](https://graphics.stanford.edu/~comba/papers/aa-93-09-sibgrapi-paper.pdf). Background on retaining shared dependence in range calculations, useful when a warp reuses an underlying noise term.

[3] [John Amanatides and Andrew Woo, A Fast Voxel Traversal Algorithm for Ray Tracing, Eurographics 1987 proceedings](https://diglib.eg.org/collections/67ae502b-622c-4551-a9fc-1e74d1cea4bf). Background on grid traversal. The ownership, tie and far-plane conventions in this study are specified separately in Phase 1.

[4] [Éric Galin and coauthors, Segment Tracing Using Local Lipschitz Bounds](https://doi.org/10.1111/cgf.13951). Background on using local slope bounds to advance along continuous rays. The native centre margin and ordered digital sequence are essential here. A continuous intersection alone cannot settle occupancy.

## Engine snapshot

This study uses the experimental branch at revision 1ef6b29. The relevant files are the [density definition](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/1ef6b29/frontier/world/src/volume_fbm.rs), [GPU traversal](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/1ef6b29/frontier/renderer/src/bin/volume_fbm/trace.wgsl) and [viewer and streaming logic](https://github.com/DrewPhi/MicroVoxelProceduralGeneration/blob/1ef6b29/frontier/renderer/src/bin/volume_fbm.rs).

The seven tail weights are 512, 256, 128, 64, 32, 16 and 8. The absolute lower magnitude is $32(512+256)+16(128+64+32)+8(16+8)=28{,}352$. Each integer maximum is one less than its negative magnitude before weighting. This explains the 1,016-unit difference used in Phase 4.

## Decision

Keep the generator contract broad. Carry point evaluation, signed regional ranges, dependency supports and optional local planes as separate capabilities. Use the exact local prefix as a benchmark for cheaper heuristics. The best opportunity for a large gain is sharing proofs across pixels and frames, provided the measured reuse pays for building them. The strongest immediate conclusion is a way to quantify that opportunity without committing to a particular terrain aesthetic.
