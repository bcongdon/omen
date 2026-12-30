//! What knowing an input before the choice would gain (ADR 0013).
//!
//! A rule that maps bins of the input to candidates is chosen on four fifths
//! of the worlds and valued on the rest, so noise earns nothing on average.
//! The rule of the ranking decides what "valued" means.

/// Parts that the worlds are dealt into.
pub const FOLDS: usize = 5;

/// Most thresholds tried for a tail. Fewer distinct outcomes are all tried.
const LEVELS: usize = 64;

/// Most rules mixed against the worst scenario.
const MIXED: usize = 64;

/// Worlds sorted by one input.
pub struct Bins {
    pub of: Vec<u32>,
    pub count: usize,
}

/// Outcomes of one scenario cell, by candidate and world.
pub struct Cell<'a> {
    pub weights: &'a [f64],
    pub scores: Vec<&'a [f64]>,
}

/// What the ranking maximizes.
pub enum Goal {
    /// Expected utility.
    Mean,
    /// The mean of the worst share of worlds.
    Tail(Tail),
    /// The largest regret over scenarios, which is a loss.
    Regret,
}

/// Outcomes prepared for a lower tail.
pub struct Tail {
    share: f64,
    levels: Vec<f64>,
    /// By candidate and world, how many levels lie at or below the outcome.
    place: Vec<Vec<u8>>,
    /// Every world and candidate, from the worst outcome up.
    order: Vec<(u32, u32)>,
}

/// Weighted sums by fold, then bin and candidate.
pub struct Sums {
    pub mass: Vec<Vec<f64>>,
    pub sums: Vec<Vec<f64>>,
}

pub fn sums(bins: &Bins, weights: &[f64], scores: &[&[f64]], counts: Option<&[u32]>) -> Sums {
    let width = scores.len();
    let mut table = Sums {
        mass: vec![vec![0.0; bins.count]; FOLDS],
        sums: vec![vec![0.0; bins.count * width]; FOLDS],
    };
    for (row, bin) in bins.of.iter().enumerate() {
        let weight = weights[row] * times(counts, row);
        if weight == 0.0 {
            continue;
        }
        let (fold, bin) = (row % FOLDS, *bin as usize);
        table.mass[fold][bin] += weight;
        for (cell, scores) in table.sums[fold][bin * width..].iter_mut().zip(scores) {
            *cell += weight * scores[row];
        }
    }
    table
}

fn times(counts: Option<&[u32]>, row: usize) -> f64 {
    counts.map_or(1.0, |c| f64::from(c[row]))
}

/// The gain on held-out worlds from choosing within each bin, over one choice
/// for all. Negative values are sampling error.
pub fn gain(goal: &Goal, bins: &Bins, cells: &[Cell<'_>], counts: Option<&[u32]>) -> f64 {
    match goal {
        Goal::Mean => mean(bins, &cells[0], counts),
        Goal::Tail(tail) => tail.gain(bins, &cells[0], counts),
        Goal::Regret => regret(bins, cells, counts),
    }
}

fn mean(bins: &Bins, cell: &Cell<'_>, counts: Option<&[u32]>) -> f64 {
    let width = cell.scores.len();
    let table = sums(bins, cell.weights, &cell.scores, counts);
    let total: f64 = table.mass.iter().flatten().sum();
    let mut gained = 0.0;
    for fold in 0..FOLDS {
        let train = others(&table.sums, fold);
        let base = top(&whole(&train, width), 0);
        for bin in 0..bins.count {
            let row = bin * width..(bin + 1) * width;
            let pick = top(&train[row.clone()], base);
            let held = &table.sums[fold][row];
            gained += held[pick] - held[base];
        }
    }
    if total > 0.0 { gained / total } else { 0.0 }
}

/// The sum over every fold but one.
fn others(parts: &[Vec<f64>], fold: usize) -> Vec<f64> {
    let mut train = vec![0.0; parts[0].len()];
    for (_, other) in parts.iter().enumerate().filter(|(f, _)| *f != fold) {
        train.iter_mut().zip(other).for_each(|(t, v)| *t += v);
    }
    train
}

/// The sum over bins, by candidate.
fn whole(train: &[f64], width: usize) -> Vec<f64> {
    let mut whole = vec![0.0; width];
    for (cell, value) in train.iter().enumerate() {
        whole[cell % width] += value;
    }
    whole
}

/// The largest entry. `favorite` wins ties.
fn top(values: &[f64], favorite: usize) -> usize {
    let better = |best: usize, k: usize| if values[k] > values[best] { k } else { best };
    (0..values.len()).fold(favorite, better)
}

// ---- tails ------------------------------------------------------------
//
// The mean of the worst share `a` of a law is the largest value over `t` of
// `t - E[max(t - Y, 0)] / a`. For a fixed `t` the best rule takes, in each bin,
// the candidate with the least shortfall, so a search over `t` finds the best
// rule for the tail of all worlds together.

impl Tail {
    pub fn new(share: f64, scores: &[&[f64]]) -> Tail {
        let rows = scores.first().map_or(0, |s| s.len());
        let mut order: Vec<(u32, u32)> =
            (0..rows as u32).flat_map(|r| (0..scores.len() as u32).map(move |k| (r, k))).collect();
        let value = |(row, k): (u32, u32)| scores[k as usize][row as usize];
        order.sort_by(|a, b| value(*a).total_cmp(&value(*b)));
        let mut levels: Vec<f64> = order.iter().map(|at| value(*at)).collect();
        levels.dedup();
        if levels.len() > LEVELS {
            // Half of them where the threshold of the best rule is likely.
            let (half, near) = (LEVELS / 2, (2.0 * share).min(1.0));
            let step = |i: usize| (i + 1) as f64 / half as f64;
            let low = (0..half).map(|i| near * step(i));
            let high = (0..half).map(|i| near + (1.0 - near) * step(i));
            let last = order.len() - 1;
            let at = |p: f64| value(order[((p * order.len() as f64) as usize).min(last)]);
            levels = low.chain(high).map(at).collect();
            levels.dedup();
        }
        let below = |y: &f64| levels.partition_point(|t| t <= y) as u8;
        let place = scores.iter().map(|s| s.iter().map(below).collect()).collect();
        Tail { share, levels, place, order }
    }

    fn gain(&self, bins: &Bins, cell: &Cell<'_>, counts: Option<&[u32]>) -> f64 {
        let (width, depth) = (cell.scores.len(), self.levels.len());
        let size = bins.count * width * depth;
        // Mass and outcomes by fold, then bin, candidate and level.
        let mut mass = vec![vec![0.0; size]; FOLDS];
        let mut sum = mass.clone();
        let mut total = [0.0; FOLDS];
        for (row, bin) in bins.of.iter().enumerate() {
            let weight = cell.weights[row] * times(counts, row);
            if weight == 0.0 {
                continue;
            }
            let fold = row % FOLDS;
            total[fold] += weight;
            for (k, scores) in cell.scores.iter().enumerate() {
                let level = self.place[k][row] as usize;
                if level < depth {
                    let at = (*bin as usize * width + k) * depth + level;
                    mass[fold][at] += weight;
                    sum[fold][at] += weight * scores[row];
                }
            }
        }
        let all: f64 = total.iter().sum();
        if all <= 0.0 {
            return 0.0;
        }
        let mut chosen = Vec::with_capacity(FOLDS);
        for (fold, held) in total.iter().enumerate() {
            let short = self.shortfalls(&others(&mass, fold), &others(&sum, fold));
            chosen.push(self.choose(&short, width, self.share * (all - held)));
        }
        let informed = |row: usize| chosen[row % FOLDS].1[bins.of[row] as usize];
        let blind = |row: usize| chosen[row % FOLDS].0;
        let worst = |pick: &dyn Fn(usize) -> usize| self.mean(cell, counts, all, pick);
        worst(&informed) - worst(&blind)
    }

    /// Shortfalls below each level, from masses and sums between levels.
    fn shortfalls(&self, mass: &[f64], sum: &[f64]) -> Vec<f64> {
        let depth = self.levels.len();
        let mut short = Vec::with_capacity(mass.len());
        for (mass, sum) in mass.chunks(depth).zip(sum.chunks(depth)) {
            let (mut m, mut s) = (0.0, 0.0);
            for (level, t) in self.levels.iter().enumerate() {
                m += mass[level];
                s += sum[level];
                short.push(t * m - s);
            }
        }
        short
    }

    /// The best single candidate, and the best one for each bin.
    fn choose(&self, short: &[f64], width: usize, tail: f64) -> (usize, Vec<usize>) {
        let depth = self.levels.len();
        let bins = short.len() / (width * depth);
        // A fold may hold every world there is, which leaves nothing to learn from.
        if tail <= 0.0 {
            return (0, vec![0; bins]);
        }
        let at = |bin: usize, k: usize, level: usize| -short[(bin * width + k) * depth + level];
        let value = |level: usize, gained: f64| self.levels[level] + gained / tail;
        let mut base = (f64::NEG_INFINITY, 0);
        for k in 0..width {
            for level in 0..depth {
                let found = value(level, (0..bins).map(|bin| at(bin, k, level)).sum());
                if found > base.0 {
                    base = (found, k);
                }
            }
        }
        let mut best = (f64::NEG_INFINITY, Vec::new());
        for level in 0..depth {
            let pick = |bin: usize| {
                let row: Vec<f64> = (0..width).map(|k| at(bin, k, level)).collect();
                top(&row, base.1)
            };
            let rule: Vec<usize> = (0..bins).map(pick).collect();
            let gained = rule.iter().enumerate().map(|(bin, k)| at(bin, *k, level)).sum();
            let found = value(level, gained);
            if found > best.0 {
                best = (found, rule);
            }
        }
        (base.1, best.1)
    }

    /// The mean of the worst share when each world takes the candidate it is
    /// given.
    fn mean(
        &self,
        cell: &Cell<'_>,
        counts: Option<&[u32]>,
        total: f64,
        pick: &dyn Fn(usize) -> usize,
    ) -> f64 {
        let tail = self.share * total;
        let (mut left, mut sum) = (tail, 0.0);
        for (row, k) in &self.order {
            let (row, k) = (*row as usize, *k as usize);
            if pick(row) != k {
                continue;
            }
            let weight = (cell.weights[row] * times(counts, row)).min(left);
            sum += weight * cell.scores[k][row];
            left -= weight;
            if left <= 0.0 {
                break;
            }
        }
        sum / (tail - left.max(0.0))
    }
}

// ---- regret -----------------------------------------------------------
//
// Regret in a scenario is measured against the best single candidate there, as
// the ranking measures it. Both sides may mix rules. Otherwise an input that
// means nothing would be worth something as a coin to toss, since hedging
// between candidates can lower the largest regret.

fn regret(bins: &Bins, cells: &[Cell<'_>], counts: Option<&[u32]>) -> f64 {
    let width = cells[0].scores.len();
    let mut tables: Vec<Sums> =
        cells.iter().map(|c| sums(bins, c.weights, &c.scores, counts)).collect();
    for table in &mut tables {
        let total: f64 = table.mass.iter().flatten().sum();
        if total <= 0.0 {
            return 0.0;
        }
        table.sums.iter_mut().flatten().for_each(|v| *v /= total);
    }
    let mut informed = vec![0.0; cells.len()];
    let mut blind = informed.clone();
    for fold in 0..FOLDS {
        let train: Vec<Vec<f64>> = tables.iter().map(|t| others(&t.sums, fold)).collect();
        let (base, rule) = mixtures(&train, width);
        for (scenario, table) in tables.iter().enumerate() {
            let held = &table.sums[fold];
            let value = |mix: &Mix| -> f64 { mix.iter().map(|(p, r)| p * apply(r, held)).sum() };
            informed[scenario] += value(&rule);
            blind[scenario] += value(&base);
        }
    }
    let tops: Vec<f64> = tables
        .iter()
        .map(|t| {
            let sums: Vec<f64> =
                t.sums.iter().map(|part| whole(part, width)).fold(vec![0.0; width], |all, part| {
                    all.iter().zip(&part).map(|(a, b)| a + b).collect()
                });
            sums[top(&sums, 0)]
        })
        .collect();
    let worst = |values: &[f64]| {
        tops.iter().zip(values).map(|(t, v)| t - v).fold(f64::NEG_INFINITY, f64::max)
    };
    worst(&blind) - worst(&informed)
}

/// Rules with their probabilities. A rule gives a cell of the table per bin.
type Mix = Vec<(f64, Vec<usize>)>;

fn apply(rule: &[usize], table: &[f64]) -> f64 {
    rule.iter().map(|at| table[*at]).sum()
}

/// The mixtures with the least largest regret, without the input and with it.
fn mixtures(train: &[Vec<f64>], width: usize) -> (Mix, Mix) {
    let bins = train[0].len() / width;
    let tops: Vec<f64> = train
        .iter()
        .map(|t| {
            let all = whole(t, width);
            all[top(&all, 0)]
        })
        .collect();
    let fixed = |k: usize| (0..bins).map(|bin| bin * width + k).collect::<Vec<usize>>();
    let mixed = |odds: &[f64], at: &[usize]| -> f64 {
        odds.iter().zip(train).map(|(p, t)| p * apply(at, t)).sum()
    };
    let single = |odds: &[f64]| {
        let values: Vec<f64> = (0..width).map(|k| mixed(odds, &fixed(k))).collect();
        fixed(top(&values, 0))
    };
    let even = vec![1.0 / train.len() as f64; train.len()];
    let base = settle(train, &tops, vec![single(&even)], &single);
    let within = |odds: &[f64]| {
        let favorite = single(odds)[0];
        let pick = |bin: usize| {
            let values: Vec<f64> = (0..width).map(|k| mixed(odds, &[bin * width + k])).collect();
            bin * width + top(&values, favorite)
        };
        (0..bins).map(pick).collect::<Vec<usize>>()
    };
    let start = base.iter().map(|(_, rule)| rule.clone()).collect();
    let rule = settle(train, &tops, start, &within);
    (base, rule)
}

/// Mixes rules against the worst scenario, adding the best answer to the
/// hardest odds until none helps.
fn settle(
    train: &[Vec<f64>],
    tops: &[f64],
    mut rules: Vec<Vec<usize>>,
    answer: &dyn Fn(&[f64]) -> Vec<usize>,
) -> Mix {
    let losses = |rule: &[usize]| -> Vec<f64> {
        train.iter().zip(tops).map(|(t, top)| top - apply(rule, t)).collect()
    };
    let mut table: Vec<Vec<f64>> = rules.iter().map(|r| losses(r)).collect();
    loop {
        let (value, mix, odds) = game(&table);
        let size = table.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
        let rule = answer(&odds);
        let loss = losses(&rule);
        let reached: f64 = odds.iter().zip(&loss).map(|(p, l)| p * l).sum();
        if reached >= value - 1e-9 * size || rules.len() >= MIXED {
            return mix.into_iter().zip(rules).filter(|(p, _)| *p > 0.0).collect();
        }
        rules.push(rule);
        table.push(loss);
    }
}

/// Solves a matrix game: the mix of `columns` that minimizes the largest row.
/// Gives the value, the mix and the odds on rows that no mix can beat.
fn game(columns: &[Vec<f64>]) -> (f64, Vec<f64>, Vec<f64>) {
    let (n, m) = (columns.len(), columns[0].len());
    let least = columns.iter().flatten().fold(f64::INFINITY, |a, b| a.min(*b));
    let most = columns.iter().flatten().fold(f64::NEG_INFINITY, |a, b| a.max(*b));
    let scale = if most > least { most - least } else { 1.0 };
    // With entries in [1, 2], maximize the sum of `y` where no row passes one.
    let entry = |row: usize, k: usize| (columns[k][row] - least) / scale + 1.0;
    let wide = n + m + 1;
    let mut rows: Vec<Vec<f64>> = (0..m)
        .map(|row| {
            let mut all: Vec<f64> = (0..n).map(|k| entry(row, k)).collect();
            all.extend((0..m).map(|slack| f64::from(u8::from(slack == row))));
            all.push(1.0);
            all
        })
        .collect();
    let mut goal: Vec<f64> = (0..wide).map(|k| if k < n { -1.0 } else { 0.0 }).collect();
    let mut basis: Vec<usize> = (n..n + m).collect();
    // The first improving column and the first tightest row cannot cycle.
    for _ in 0..1000 {
        let Some(enter) = (0..n + m).find(|k| goal[*k] < -1e-12) else { break };
        let mut leave: Option<(f64, usize)> = None;
        for row in 0..m {
            if rows[row][enter] > 1e-12 {
                let ratio = rows[row][wide - 1] / rows[row][enter];
                let first = |(best, at): (f64, usize)| {
                    ratio < best || ratio == best && basis[row] < basis[at]
                };
                if leave.is_none_or(first) {
                    leave = Some((ratio, row));
                }
            }
        }
        let Some((_, leave)) = leave else { break };
        let pivot = rows[leave][enter];
        rows[leave].iter_mut().for_each(|v| *v /= pivot);
        let line = rows[leave].clone();
        let clear = |row: &mut Vec<f64>| {
            let factor = row[enter];
            row.iter_mut().zip(&line).for_each(|(v, p)| *v -= factor * p);
        };
        rows.iter_mut().enumerate().filter(|(row, _)| *row != leave).for_each(|(_, r)| clear(r));
        clear(&mut goal);
        basis[leave] = enter;
    }
    let mut mix = vec![0.0; n];
    for (row, k) in basis.iter().enumerate().filter(|(_, k)| **k < n) {
        mix[*k] = rows[row][wide - 1].max(0.0);
    }
    let share = |values: &[f64]| -> Vec<f64> {
        let total: f64 = values.iter().sum();
        values.iter().map(|v| v / total).collect()
    };
    let odds: Vec<f64> = goal[n..n + m].iter().map(|v| v.max(0.0)).collect();
    let value = (1.0 / mix.iter().sum::<f64>() - 1.0) * scale + least;
    (value, share(&mix), share(&odds))
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: usize = 4000;

    fn by(count: usize, of: impl Fn(usize) -> usize) -> Bins {
        Bins { of: (0..N).map(|row| of(row) as u32).collect(), count }
    }

    fn column(of: impl Fn(usize) -> f64) -> Vec<f64> {
        (0..N).map(of).collect()
    }

    fn cell<'a>(weights: &'a [f64], scores: &[&'a [f64]]) -> Cell<'a> {
        Cell { weights, scores: scores.to_vec() }
    }

    /// Rows cycle through 20 worlds, and folds through 5, so shifting by the
    /// cycle deals every kind of world to every fold.
    fn kind(row: usize) -> usize {
        (row + row / 20) % 20
    }

    #[test]
    fn too_few_worlds_to_learn_from_are_worth_nothing() {
        let (weights, a, b) = (vec![1.0; 1], vec![0.0; 1], vec![1.0; 1]);
        let bins = Bins { of: vec![0], count: 1 };
        let tail = Goal::Tail(Tail::new(0.5, &[&a, &b]));
        for goal in [Goal::Mean, tail, Goal::Regret] {
            assert_eq!(gain(&goal, &bins, &[cell(&weights, &[&a, &b])], None), 0.0);
        }
    }

    #[test]
    fn a_game_has_its_known_value() {
        // Matching pennies, then a game with a saddle.
        let (value, mix, odds) = game(&[vec![0.0, 1.0], vec![1.0, 0.0]]);
        assert!((value - 0.5).abs() < 1e-12 && (mix[0] - 0.5).abs() < 1e-12, "{value} {mix:?}");
        assert!((odds[0] - 0.5).abs() < 1e-12);
        let (value, mix, _) = game(&[vec![3.0, 5.0], vec![4.0, 4.0]]);
        assert!((value - 4.0).abs() < 1e-12 && mix[1] == 1.0, "{value} {mix:?}");
        let (value, mix, _) = game(&[vec![-7.0], vec![-9.0]]);
        assert_eq!((value, mix), (-9.0, vec![0.0, 1.0]));
        // Rows 0 and 1 mix two thirds and one third: 2p = 1 - p.
        let (value, ..) = game(&[vec![2.0, 0.0, 0.0], vec![0.0, 1.0, 0.5]]);
        assert!((value - 2.0 / 3.0).abs() < 1e-12, "{value}");
    }

    #[test]
    fn a_tail_values_what_avoids_the_worst_worlds() {
        // Safe pays 0. Risky pays 10, but -10 in one world of ten, which the
        // input announces. The worst fifth of risky averages 0, so a rule that
        // steps aside averages 5 there: half its worlds pay 0 and half 10.
        let safe = column(|_| 0.0);
        let risky = column(|row| if kind(row) < 2 { -10.0 } else { 10.0 });
        let weights = column(|_| 1.0);
        let scores = [&*safe, &*risky];
        let goal = Goal::Tail(Tail::new(0.2, &scores));
        let warned = by(2, |row| usize::from(kind(row) < 2));
        let value = gain(&goal, &warned, &[cell(&weights, &scores)], None);
        assert!((value - 5.0).abs() < 1e-9, "{value}");
        // The same worlds in groups that say nothing are worth nothing.
        let noise = by(4, |row| kind(row) % 2 + 2 * (row / 400 % 2));
        let value = gain(&goal, &noise, &[cell(&weights, &scores)], None);
        assert!(value.abs() < 1e-9, "{value}");
    }

    #[test]
    fn a_whole_tail_is_the_mean() {
        let a = column(|row| ((row * 7919) % 1009) as f64);
        let b = column(|row| ((row * 104_729) % 997) as f64);
        let weights = column(|row| 1.0 + (row % 3) as f64);
        let scores = [&*a, &*b];
        let bins = by(8, |row| (row * 7919) % 1009 * 8 / 1009);
        let whole = Goal::Tail(Tail::new(1.0, &scores));
        let tail = gain(&whole, &bins, &[cell(&weights, &scores)], None);
        let mean = gain(&Goal::Mean, &bins, &[cell(&weights, &scores)], None);
        assert!((tail - mean).abs() < 1e-9, "{tail} {mean}");
    }

    #[test]
    fn regret_values_what_no_coin_could_do() {
        // In the first scenario `a` pays 1 and in the second `b` does, whatever
        // the input says. A fair coin already halves the regret of one choice,
        // and sorting worlds at random is no better than a coin.
        let (one, zero, weights) = (column(|_| 1.0), column(|_| 0.0), column(|_| 1.0));
        let cells = [cell(&weights, &[&one, &zero]), cell(&weights, &[&zero, &one])];
        let noise = by(2, |row| kind(row) % 2);
        assert!(gain(&Goal::Regret, &noise, &cells, None).abs() < 1e-9);
        // Now each payment comes only in the half of worlds where the input is
        // 1 in the first scenario, and 0 in the second. Knowing it earns both.
        let up = column(|row| (kind(row) % 2) as f64);
        let down = column(|row| 1.0 - (kind(row) % 2) as f64);
        let cells = [cell(&weights, &[&up, &zero]), cell(&weights, &[&zero, &down])];
        let value = gain(&Goal::Regret, &noise, &cells, None);
        assert!((value - 0.25).abs() < 1e-9, "{value}");
    }

    /// One scenario leaves expected utility, on the held-out worlds too.
    #[test]
    fn regret_in_one_scenario_is_the_mean() {
        let a = column(|row| ((row * 7919) % 1009) as f64);
        let b = column(|row| ((row * 104_729) % 997) as f64);
        let weights = column(|_| 1.0);
        let bins = by(8, |row| (row * 7919) % 1009 * 8 / 1009);
        let cells = [cell(&weights, &[&a, &b])];
        let regret = gain(&Goal::Regret, &bins, &cells, None);
        let mean = gain(&Goal::Mean, &bins, &cells, None);
        assert!((regret - mean).abs() < 1e-9, "{regret} {mean}");
    }
}
