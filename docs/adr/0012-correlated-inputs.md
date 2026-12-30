# ADR 0012: Correlated inputs

**Decision for M5A · 2026-12-30.** Adds the two processes that [ADR 0006](0006-m1-ambiguities-and-surface-contracts.md) deferred.

Independent draws understate how often several inputs are bad together. The language had `ar1` for one series and `bootstrap_window` for one block of a history. It had nothing for inputs that move together by a stated correlation, and a longer resampled path took a key per block and arithmetic on positions.

## Gaussian copula

~~~omn
let link = guess(0.4, "costs rise when orders do");
fn profit(q: Int) -> Real {
    let (orders, cost) = sample(("quarter", q),
        GaussianCopula((Normal(m, v), Gamma(a, b)), [[1, link], [link, 1]]), latent);
    orders - cost
}
~~~

`GaussianCopula((law, …), matrix)` is a law over tuples, used by `sample` and `believe` like any other. A signature cannot name a tuple type, so take it apart where it is drawn.

1. **Algorithm.** Component `i` is the position in the tuple. `Zᵢ = Φ⁻¹(Uᵢ)`, where `Uᵢ` is uniform `i` of the draw's own address. `S = LZ` with `L` the unpivoted lower Cholesky factor of the matrix, and the value is `Fᵢ⁻¹(Φ(Sᵢ))`. A `Bernoulli` counts `false` before `true`, so a positive correlation makes `true` go with high values.
2. **One address, one vector.** The whole tuple is one draw, memoized with one descriptor that covers every law and the matrix. Policies and scenarios share it, and another matrix at the same key is E-KEY. Drawing each component at its own key was rejected: two calls could then disagree about the matrix without anyone noticing.
3. **The matrix** is square, symmetric, has a unit diagonal and one row per law, and is positive definite. Entries compare exactly for symmetry. A pivot at or below 1e-12 is singular. The message says which condition failed. It is E-REFINEMENT where the written values show it and E-NUMERIC in a run. Nothing is repaired: the nearest valid matrix is not what the author wrote.
4. **Correlation is that of the normal scores.** Normal components have the correlations as written. Others have the same ranks but another Pearson correlation.
5. **Sources and learning.** Every component carries the sources of the whole law. As inputs to information value the components of a joint belief are separate, named `site.0`, `site.1` and so on. Learning one tells what it implies about the others.
6. **Sweeps** of a constant used as a correlation stay strictly between -1 and 1. A factor that makes the matrix singular fails that sweep point, which the row says.
7. The result is Real, so `check exact` refuses it.

## Moving blocks

`bootstrap_blocks(key, xs, block, count, event)` returns `count` rows. Row `i` is `xs[J + i mod block]`, where `J` is uniform over the `len(xs) - block + 1` starts and drawn at `(key, i / block)`. The last block is cut when `count` is not a multiple.

It lowers to one `bootstrap_window` per block and one operation that joins them, so blocks keep every rule of [ADR 0010](0010-lists-as-data-and-trajectories.md#windows): whole rows, their sources, the history in the descriptor, exact enumeration and E-KEY. ADR 0010 argued that one call for a whole horizon would hide the keys that let two policies share a path. The key is now part of the definition: block `b` of `"months"` is the draw `("months", b)`, so a longer horizon extends a path without changing it, and policies share it.

The join between blocks is a break in the history, and part of the model.

## Bytecode

`Law::GaussianCopula`, `Pure::Blocks` and `Pure::Joined` come last in their enums, as ADR 0010 requires, so models that do not use them keep their digests. All three run in the scalar machine, in 64 lanes and beside compiled code, with the engine's own `Φ`, `Φ⁻¹` and square root, so results match bit for bit on every backend.
