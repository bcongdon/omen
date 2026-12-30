//! Depth-first ordering and cycle discovery, without recursion.

/// Postorder over nodes reachable from `roots`, plus one path per distinct cycle.
/// A cycle `[a, b]` means `a -> b -> a`.
pub(crate) fn visit(
    roots: impl IntoIterator<Item = usize>,
    edges: &[Vec<usize>],
) -> (Vec<usize>, Vec<Vec<usize>>) {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        New,
        Open,
        Done,
    }
    let mut state = vec![State::New; edges.len()];
    let mut in_cycle = vec![false; edges.len()];
    let (mut order, mut cycles) = (Vec::new(), Vec::new());
    for root in roots {
        if state[root] != State::New {
            continue;
        }
        state[root] = State::Open;
        let mut path = vec![(root, 0)];
        while let Some((node, next)) = path.last_mut() {
            let node = *node;
            let Some(&target) = edges[node].get(*next) else {
                state[node] = State::Done;
                order.push(node);
                path.pop();
                continue;
            };
            *next += 1;
            match state[target] {
                State::New => {
                    state[target] = State::Open;
                    path.push((target, 0));
                }
                State::Open => {
                    let start = path.iter().position(|(n, _)| *n == target).unwrap_or(0);
                    let cycle: Vec<usize> = path[start..].iter().map(|(n, _)| *n).collect();
                    // Overlapping cycles share a cause. One report per knot is enough.
                    if !cycle.iter().any(|n| in_cycle[*n]) {
                        cycle.iter().for_each(|n| in_cycle[*n] = true);
                        cycles.push(cycle);
                    }
                }
                State::Done => {}
            }
        }
    }
    (order, cycles)
}

#[cfg(test)]
mod tests {
    use super::visit;

    #[test]
    fn orders_and_finds_cycles() {
        let edges = vec![vec![1, 2], vec![2], vec![], vec![4], vec![3]];
        assert_eq!(visit([0], &edges), (vec![2, 1, 0], vec![]));
        let (order, cycles) = visit(0..5, &edges);
        assert_eq!(order, [2, 1, 0, 4, 3]);
        assert_eq!(cycles, [vec![3, 4]]);
        assert_eq!(visit([0], &[vec![0]]).1, [vec![0]]);
    }

    #[test]
    fn long_chains_do_not_recurse() {
        let edges: Vec<Vec<usize>> = (0..200_000).map(|i| vec![(i + 1) % 200_000]).collect();
        assert_eq!(visit([0], &edges).1[0].len(), 200_000);
    }
}
