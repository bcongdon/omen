//! Reference values, identities and bit pins for the portable functions.

use omen_vm::math::*;

fn close(actual: f64, expected: f64, relative: f64) {
    let error = (actual - expected).abs();
    assert!(error <= relative * expected.abs(), "{actual:e} is not {expected:e}");
}

fn ulps(a: f64, b: f64) -> u64 {
    (a.to_bits() as i64).abs_diff(b.to_bits() as i64)
}

/// A spread of magnitudes.
fn sweep() -> impl Iterator<Item = f64> {
    (0..4000).map(|i| (f64::from(i) * 0.0137 - 27.0) * 1.000_001 + 1e-7)
}

#[test]
fn elementary_functions_are_within_an_ulp_of_the_platform() {
    for x in sweep() {
        assert!(ulps(exp(x), x.exp()) <= 1, "exp {x}");
        assert!(ulps(ln(x.abs()), x.abs().ln()) <= 1, "ln {x}");
        let small = x * 1e-4;
        assert!(ulps(ln_1p(small), small.ln_1p()) <= 4, "ln_1p {small}");
    }
    for x in [1e-320, 1e-300, 1.0, 1e300, f64::MAX] {
        assert!(ulps(ln(x), x.ln()) <= 1, "ln {x}");
    }
    for x in [-745.0, -709.0, -1e-12, 0.0, 709.0, 709.78] {
        assert!(ulps(exp(x), x.exp()) <= 1, "exp {x}");
    }
    assert_eq!((exp(710.0), exp(-746.0), ln(0.0)), (f64::INFINITY, 0.0, f64::NEG_INFINITY));
    assert!(ln(-1.0).is_nan());
}

#[test]
fn special_functions_match_reference_values() {
    close(erfc(0.5), 0.479_500_122_186_953_5, 1e-15);
    close(erfc(1.0), 0.157_299_207_050_285_13, 1e-15);
    close(erfc(2.0), 0.004_677_734_981_047_266, 1e-15);
    close(erfc(5.0), 1.537_459_794_428_035e-12, 1e-14);
    close(erfc(10.0), 2.088_487_583_762_545e-45, 1e-14);
    close(ln_gamma(0.5), 0.572_364_942_924_700_1, 1e-15);
    close(ln_gamma(10.0), 12.801_827_480_081_47, 1e-15);
    close(ln_gamma(100.0), 359.134_205_369_575_4, 1e-15);
    let mut x = 0.01;
    while x < 40.0 {
        // Γ(x + 1) = x Γ(x), across every branch.
        let gap = ln_gamma(x + 1.0) - ln_gamma(x) - ln(x);
        assert!(gap.abs() < 2e-14 * ln_gamma(x + 1.0).abs().max(1.0), "{x}: {gap}");
        x += 0.0173;
    }
}

#[test]
fn normal_quantile_matches_and_inverts() {
    close(normal_quantile(0.975), 1.959_963_984_540_054, 1e-15);
    close(normal_quantile(0.95), 1.644_853_626_951_472_2, 1e-15);
    close(normal_quantile(0.75), 0.674_489_750_196_081_7, 1e-15);
    close(normal_quantile(0.001), -3.090_232_306_167_813, 1e-15);
    close(normal_quantile(1e-10), -6.361_340_902_404_056, 1e-15);
    assert_eq!(normal_quantile(0.5), 0.0);
    assert_eq!(normal_quantile(1.0), f64::INFINITY);
    assert!(normal_quantile(1.5).is_nan());
    let mut last = f64::NEG_INFINITY;
    for i in 1..10_000 {
        let p = f64::from(i) / 10_000.0;
        let x = normal_quantile(p);
        assert!(x > last);
        close(normal_cdf(x), p, 1e-14);
        last = x;
    }
    for p in [1e-300, 1e-40, 1e-12] {
        close(normal_cdf(normal_quantile(p)), p, 1e-12);
    }
}

#[test]
fn incomplete_functions_have_closed_forms() {
    for i in 1..100 {
        let x = f64::from(i) / 100.0;
        close(beta_cdf(1.0, 1.0, x).unwrap(), x, 1e-14);
        close(beta_cdf(2.0, 1.0, x).unwrap(), x * x, 1e-14);
        let arcsine = 2.0 / std::f64::consts::PI * x.sqrt().asin();
        close(beta_cdf(0.5, 0.5, x).unwrap(), arcsine, 1e-13);
        let y = 10.0 * x;
        close(gamma_cdf(1.0, y).unwrap(), -(-y).exp_m1(), 1e-13);
        close(gamma_cdf(2.0, y).unwrap(), 1.0 - (-y).exp() * (1.0 + y), 1e-12);
    }
}

const SHAPES: [f64; 7] = [0.05, 0.5, 1.0, 2.0, 7.5, 40.0, 900.0];
const LEVELS: [f64; 9] = [1e-9, 0.001, 0.1, 0.3, 0.5, 0.7, 0.9, 0.999, 1.0 - 1e-9];

#[test]
fn beta_quantiles_invert() {
    for a in SHAPES {
        for b in SHAPES {
            let mut last = 0.0;
            for p in LEVELS {
                let x = beta_quantile(a, b, p).unwrap();
                assert!(x >= last, "Beta({a}, {b}) at {p}");
                last = x;
                // Near one, neighbouring numbers are too far apart to invert.
                if x > 1e-300 && x < 0.999 {
                    close(beta_cdf(a, b, x).unwrap(), p, 1e-10);
                }
            }
        }
    }
    close(beta_quantile(1.0, 1.0, 0.3).unwrap(), 0.3, 1e-15);
    close(beta_quantile(2.0, 1.0, 0.09).unwrap(), 0.3, 1e-15);
}

#[test]
fn gamma_quantiles_invert() {
    for a in SHAPES {
        let mut last = 0.0;
        for p in LEVELS {
            let x = gamma_quantile(a, 1.0, p).unwrap();
            assert!(x >= last, "Gamma({a}) at {p}");
            last = x;
            if x > 1e-300 {
                close(gamma_cdf(a, x).unwrap(), p, 1e-10);
            }
        }
    }
    // Gamma(1, r) is exponential.
    for p in LEVELS {
        close(gamma_quantile(1.0, 4.0, p).unwrap(), -(-p).ln_1p() / 4.0, 1e-13);
    }
}

#[test]
fn poisson_quantile_is_the_first_count_strictly_above() {
    for mean in [0.01f64, 0.7, 3.0, 25.0] {
        for p in LEVELS {
            let (mut term, mut sum, mut k) = ((-mean).exp(), (-mean).exp(), 0);
            while sum <= p {
                k += 1;
                term *= mean / f64::from(k);
                sum += term;
            }
            assert_eq!(poisson_quantile(mean, p).unwrap(), i64::from(k), "{mean} at {p}");
        }
    }
    let k = poisson_quantile(1e6, 0.5).unwrap();
    assert!((999_998..=1_000_002).contains(&k), "{k}");
}

#[test]
fn bad_inputs_name_the_operation() {
    let fault = beta_quantile(-1.0, 1.0, 0.5).unwrap_err();
    assert_eq!(fault.context["operation"], "beta quantile");
    assert!(gamma_quantile(1.0, 0.0, 0.5).is_err());
    assert!(poisson_quantile(1.0, 1.0).is_err());
}

/// Native and WASM must produce these exact bits.
#[test]
fn bits_are_pinned() {
    let mut hasher = blake3::Hasher::new();
    let mut put = |x: f64| {
        hasher.update(&x.to_bits().to_le_bytes());
    };
    for i in 1..200 {
        let p = f64::from(i) / 200.0;
        let x = f64::from(i) * 0.173 - 17.0;
        for y in [ln(p), exp(x), erfc(x), ln_gamma(p * 30.0), normal_quantile(p)] {
            put(y);
        }
        put(beta_quantile(2.5, 7.0, p).unwrap());
        put(gamma_quantile(3.5, 2.0, p).unwrap());
    }
    assert_eq!(hasher.finalize().to_hex().as_str(), GOLDEN);
}

const GOLDEN: &str = "3b40712ae97ae7b5bf8142b65f469180dcdebc433b1f56604ac22a106ae78b9f";

#[test]
fn powers_match_the_platform() {
    for i in 1..2_000 {
        let base = f64::from(i) * 0.0137;
        for exponent in [-7.5, -3.0, -0.5, 0.5, 1.0, 2.0, 3.3, 17.0, 63.0, 100.5] {
            let (ours, platform) = (pow(base, exponent), base.powf(exponent));
            // A large result of a fractional power carries the error of `ln`, scaled.
            close(ours, platform, 1e-13);
        }
    }
    assert_eq!(pow(2.0, 10.0), 1024.0);
    assert_eq!(pow(-2.0, 3.0), -8.0);
    assert_eq!(pow(-2.0, -2.0), 0.25);
    assert_eq!(pow(2.0, -1074.0), f64::from_bits(1));
    assert_eq!((pow(0.0, 2.5), pow(0.0, 0.0), pow(10.0, 400.0)), (0.0, 1.0, f64::INFINITY));
    assert!(pow(-8.0, 0.5).is_nan() && pow(0.0, -1.0).is_nan() && pow(f64::NAN, 1.0).is_nan());
}

#[test]
fn library_bits_are_golden() {
    let golden = [
        (exp(1.0), 0x4005_bf0a_8b14_576a_u64),
        (ln(10.0), 0x4002_6bb1_bbb5_5516_u64),
        (pow(2.0, 0.5), 0x3ff6_a09e_667f_3bcd_u64),
        (pow(1.05, 2.5), 0x3ff2_135b_e863_163d_u64),
        (pow(10.0, -3.3), 0x3f40_6c43_6388_750f_u64),
        (normal_cdf(1.96), 0x3fef_3337_9d3b_d367_u64),
        (normal_quantile(0.975), 0x3fff_5c03_31ee_ff82_u64),
    ];
    for (value, bits) in golden {
        assert_eq!(value.to_bits(), bits, "{value}");
    }
}
