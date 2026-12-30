//! Law construction, sampling, exact supports and conjugate updates.

use omen_diag::{Code, Phase};
use omen_mir::Law;
use omen_types::Rational;
use omen_vm::laws::*;
use omen_vm::rng::SAMPLE;
use omen_vm::{Dist, Key, Mode, Num, Stream, Val};

fn r(num: i128, den: i128) -> Rational {
    Rational::new(num, den).unwrap()
}

fn q(num: i128, den: i128) -> Val {
    Val::Num(Num::Rat(r(num, den)))
}

fn x(value: f64) -> Val {
    Val::Num(Num::Real(value))
}

fn n(value: i64) -> Val {
    Val::Num(Num::int(value))
}

fn list(items: Vec<Val>) -> Val {
    Val::List(items.into())
}

fn dist(family: Law, args: Vec<Val>) -> Dist {
    match law(family, args).unwrap() {
        Val::Law(dist) => (*dist).clone(),
        other => panic!("{other}"),
    }
}

fn categorical(outcomes: Vec<Val>, weights: Vec<Val>) -> Dist {
    dist(Law::Categorical, vec![list(outcomes), list(weights)])
}

fn stream(world: i64) -> Stream {
    Stream::new(11, SAMPLE, world, "t.omn", &Key::Str("k".into()))
}

fn params(dist: &Dist) -> Vec<Val> {
    match dist {
        Dist::Named(_, args) => args.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn constructors_validate() {
    let refused = |family, args| {
        let fault = law(family, args).unwrap_err();
        assert_eq!((fault.code, fault.phase), (Code::ENumeric, Phase::Vm));
        assert!(fault.context.contains_key("parameter"));
    };
    refused(Law::Bernoulli, vec![q(3, 2)]);
    refused(Law::Beta, vec![n(0), n(1)]);
    refused(Law::UniformInt, vec![n(2), n(1)]);
    refused(Law::Normal, vec![n(0), n(0)]);
    refused(Law::Gamma, vec![n(1), n(-1)]);
    refused(Law::Poisson, vec![n(0)]);
    refused(Law::Uniform, vec![n(1), n(1)]);
    refused(Law::LogNormal90, vec![n(0), n(1)]);
    refused(Law::Categorical, vec![list(vec![n(1)]), list(vec![q(1, 2)])]);
    refused(Law::Categorical, vec![list(vec![]), list(vec![])]);
}

#[test]
fn simplexes_are_exact_or_normalized() {
    assert!(simplex(&[q(1, 3), q(2, 3)], Mode::Exact).is_ok());
    assert!(simplex(&[q(1, 3), q(1, 3)], Mode::Sampled).is_err());
    assert!(simplex(&[q(-1, 2), q(3, 2)], Mode::Exact).is_err());
    assert!(simplex(&[x(0.5), x(0.51)], Mode::Sampled).is_err());
    let Val::List(weights) = simplex(&[x(0.5), x(0.5 + 1e-13)], Mode::Sampled).unwrap() else {
        panic!("a list")
    };
    let total: f64 = weights.iter().map(|w| w.number().unwrap().to_f64()).sum();
    assert!((total - 1.0).abs() < 1e-15);
}

#[test]
fn discrete_draws_follow_the_cumulative_order() {
    let coin = dist(Law::Bernoulli, vec![q(1, 4)]);
    assert_eq!(quantile(&coin, 0.2499).unwrap(), Val::Bool(true));
    assert_eq!(quantile(&coin, 0.25).unwrap(), Val::Bool(false));
    let three = categorical(vec![n(10), n(20), n(30), n(40)], vec![q(1, 2), n(0), q(1, 2), n(0)]);
    assert_eq!(quantile(&three, 0.4999).unwrap(), n(10));
    // A boundary belongs to the next positive mass.
    assert_eq!(quantile(&three, 0.5).unwrap(), n(30));
    assert_eq!(quantile(&three, 1.0 - f64::EPSILON / 2.0).unwrap(), n(30));
    // Sums that round short of one still land on a positive outcome.
    let tenths = categorical((0..11).map(n).collect(), {
        let mut w = vec![x(0.1); 10];
        w.push(x(0.0));
        w
    });
    assert_eq!(quantile(&tenths, 1.0 - f64::EPSILON / 2.0).unwrap(), n(9));
}

#[test]
fn draws_are_the_quantile_of_the_first_uniform() {
    let laws = [
        dist(Law::Uniform01, vec![]),
        dist(Law::Beta, vec![n(2), n(5)]),
        dist(Law::Normal, vec![n(3), n(4)]),
        dist(Law::Gamma, vec![n(2), n(3)]),
        dist(Law::Poisson, vec![n(4)]),
        dist(Law::Uniform, vec![n(-2), n(5)]),
        dist(Law::LogNormal90, vec![n(5), n(20)]),
    ];
    for dist in &laws {
        for world in 0..50 {
            let s = stream(world);
            assert_eq!(draw(dist, &s).unwrap(), quantile(dist, s.uniform(0)).unwrap());
        }
    }
    let die = dist(Law::UniformInt, vec![n(1), n(6)]);
    let s = stream(4);
    let face = omen_vm::rng::uniform_int(&s, 1, 6);
    assert_eq!(draw(&die, &s).unwrap(), n(face));
}

#[test]
fn location_and_scale_are_as_specified() {
    let real = |v: Val| v.number().unwrap().to_f64();
    let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-12 * b.abs().max(1.0), "{a} {b}");
    // The second Normal parameter is a variance.
    let normal = dist(Law::Normal, vec![n(3), n(4)]);
    close(real(quantile(&normal, 0.975).unwrap()), 3.0 + 2.0 * 1.959_963_984_540_054);
    let fee = dist(Law::LogNormal90, vec![n(5), n(20)]);
    close(real(quantile(&fee, 0.05).unwrap()), 5.0);
    close(real(quantile(&fee, 0.95).unwrap()), 20.0);
    close(real(quantile(&fee, 0.5).unwrap()), 10.0);
    // The second Gamma parameter is a rate.
    let wait = dist(Law::Gamma, vec![n(1), n(4)]);
    close(real(quantile(&wait, 0.5).unwrap()), std::f64::consts::LN_2 / 4.0);
}

#[test]
fn supports_are_exact_and_drop_zeros() {
    let masses = |d: &Dist| support(d).unwrap().unwrap();
    let coin = dist(Law::Bernoulli, vec![n(1)]);
    assert_eq!(masses(&coin), [(Val::Bool(true), Rational::ONE)]);
    let die = dist(Law::UniformInt, vec![n(1), n(3)]);
    assert_eq!(masses(&die), [(n(1), r(1, 3)), (n(2), r(1, 3)), (n(3), r(1, 3))]);
    let two = categorical(vec![n(1), n(2), n(3)], vec![q(1, 4), n(0), q(3, 4)]);
    assert_eq!(masses(&two), [(n(1), r(1, 4)), (n(3), r(3, 4))]);
    assert!(support(&dist(Law::Poisson, vec![n(1)])).unwrap().is_none());
    let wide = dist(Law::UniformInt, vec![n(i64::MIN), n(i64::MAX)]);
    assert_eq!(support(&wide).unwrap_err().code, Code::EBudget);
    assert!(support(&dist(Law::Bernoulli, vec![x(0.5)])).is_err());
}

#[test]
fn descriptors_separate_laws() {
    let bytes = |d: &Dist| {
        let mut out = Vec::new();
        descriptor(d, &mut out);
        out
    };
    let half = dist(Law::Bernoulli, vec![q(1, 2)]);
    assert_eq!(bytes(&half), bytes(&dist(Law::Bernoulli, vec![q(2, 4)])));
    assert_ne!(bytes(&half), bytes(&dist(Law::Bernoulli, vec![q(1, 3)])));
    assert_ne!(bytes(&half), bytes(&dist(Law::Bernoulli, vec![x(0.5)])));
    assert_ne!(
        bytes(&dist(Law::Beta, vec![n(1), n(2)])),
        bytes(&dist(Law::Gamma, vec![n(1), n(2)]))
    );
}

#[test]
fn means_are_analytic() {
    let exact = |family, args| mean(&dist(family, args), Mode::Exact).unwrap();
    assert_eq!(exact(Law::Beta, vec![n(5), n(4)]), Num::Rat(r(5, 9)));
    assert_eq!(exact(Law::UniformInt, vec![n(1), n(6)]), Num::Rat(r(7, 2)));
    assert_eq!(exact(Law::Gamma, vec![n(3), n(2)]), Num::Rat(r(3, 2)));
    assert_eq!(exact(Law::Uniform01, vec![]), Num::Rat(r(1, 2)));
    let mix = categorical(vec![n(8), n(-6)], vec![q(1, 2), q(1, 2)]);
    assert_eq!(mean(&mix, Mode::Exact).unwrap(), Num::int(1));
    assert_eq!(mean(&mix, Mode::Sampled).unwrap(), Num::Real(1.0));
    let fee = dist(Law::LogNormal90, vec![n(5), n(20)]);
    assert!(mean(&fee, Mode::Exact).is_err());
    assert!(mean(&fee, Mode::Sampled).unwrap().to_f64() > 10.0);
    let huge = dist(Law::Beta, vec![q(i128::MAX, 2), q(1, 3)]);
    assert_eq!(mean(&huge, Mode::Exact).unwrap_err().code, Code::EBudget);
}

fn flips() -> Vec<Val> {
    [true, false, true, true].map(Val::Bool).to_vec()
}

#[test]
fn conjugate_pairs_update_exactly() {
    let posterior = |prior: &Dist, family, variance, log: &[Val]| {
        params(&update(prior, family, variance, log, Mode::Exact).unwrap().unwrap())
    };
    let beta = dist(Law::Beta, vec![n(2), n(3)]);
    assert_eq!(posterior(&beta, Law::Bernoulli, None, &flips()), [n(5), n(4)]);
    let gamma = dist(Law::Gamma, vec![n(2), n(1)]);
    assert_eq!(posterior(&gamma, Law::Poisson, None, &[n(3), n(0)]), [n(5), n(3)]);
    let normal = dist(Law::Normal, vec![n(0), n(4)]);
    let r2 = Some(Num::int(2));
    // 1/v' = 1/4 + 2/2, m' = v' * (6/2).
    assert_eq!(posterior(&normal, Law::Normal, r2, &[n(2), n(4)]), [q(12, 5), q(4, 5)]);
    let same = update(&beta, Law::Bernoulli, None, &[], Mode::Exact).unwrap().unwrap();
    assert_eq!(same, beta);
    assert!(update(&gamma, Law::Bernoulli, None, &flips(), Mode::Exact).unwrap().is_none());
}

#[test]
fn categorical_priors_follow_bayes() {
    let prior = categorical(vec![q(1, 4), q(3, 4)], vec![q(1, 2), q(1, 2)]);
    let exact =
        update(&prior, Law::Bernoulli, None, &[Val::Bool(true)], Mode::Exact).unwrap().unwrap();
    assert_eq!(params(&exact)[1], list(vec![q(1, 4), q(3, 4)]));
    let sampled =
        update(&prior, Law::Bernoulli, None, &[Val::Bool(true)], Mode::Sampled).unwrap().unwrap();
    let Val::List(weights) = &params(&sampled)[1] else { panic!("a list") };
    assert!((weights[0].number().unwrap().to_f64() - 0.25).abs() < 1e-15);
    assert!(update(&prior, Law::Poisson, None, &[n(1)], Mode::Exact).unwrap().is_none());
    assert!(update(&prior, Law::Poisson, None, &[n(1)], Mode::Sampled).unwrap().is_some());

    let certain = categorical(vec![n(0), n(1)], vec![n(1), n(0)]);
    for mode in [Mode::Exact, Mode::Sampled] {
        let fault = update(&certain, Law::Bernoulli, None, &[Val::Bool(true)], mode).unwrap_err();
        assert_eq!((fault.code, fault.phase), (Code::ESupport, Phase::Infer));
    }
}

#[test]
fn evidence_is_the_marginal_likelihood() {
    let close = |a: Option<f64>, b: f64| {
        let a = a.unwrap();
        assert!((a - b).abs() < 1e-12, "{a} {b}");
    };
    let evidence = |prior: &Dist, family, variance, log: &[Val]| {
        log_evidence(prior, family, variance, log).unwrap()
    };
    // B(4, 2) / B(1, 1) = 1/20.
    let flat = dist(Law::Beta, vec![n(1), n(1)]);
    close(evidence(&flat, Law::Bernoulli, None, &flips()), -(20f64.ln()));
    // One count under Gamma(1, 1) is geometric: 2^-(x + 1).
    let gamma = dist(Law::Gamma, vec![n(1), n(1)]);
    close(evidence(&gamma, Law::Poisson, None, &[n(2)]), -3.0 * std::f64::consts::LN_2);
    let normal = dist(Law::Normal, vec![n(0), n(1)]);
    // Two observations are jointly normal with covariance [[2, 1], [1, 2]].
    let joint = -(2.0 * std::f64::consts::PI).ln() - 0.5 * 3f64.ln() - (1.0 - 2.0 + 4.0) / 3.0;
    close(evidence(&normal, Law::Normal, Some(1.0), &[n(1), n(2)]), joint);
    let two = categorical(vec![q(1, 4), q(3, 4)], vec![q(1, 2), q(1, 2)]);
    close(evidence(&two, Law::Bernoulli, None, &[Val::Bool(true)]), 0.5f64.ln());
    close(evidence(&two, Law::Bernoulli, None, &[]), 0.0);
}

#[test]
fn particles_are_read_by_weight_in_order() {
    let bank = Dist::Particles {
        values: vec![5.0, 1.0].into(),
        weights: vec![0.25, 0.75].into(),
        digest: [9; 32],
    };
    assert_eq!(quantile(&bank, 0.2).unwrap(), x(5.0));
    assert_eq!(quantile(&bank, 0.25).unwrap(), x(1.0));
    assert_eq!(mean(&bank, Mode::Sampled).unwrap(), Num::Real(2.0));
}
