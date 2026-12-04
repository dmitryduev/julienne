//! A recipe written out and read back is the same recipe, to the last bit.

use julienne::recipe::{Family, Look, Recipe, View};
use julienne::search::Rng;

/// 20,000 recipes with arbitrary doubles in every numeric field survive JSON unchanged. This is
/// what `float_roundtrip` in Cargo.toml buys: without it serde_json's fast path reads some
/// 17-digit decimals one unit in the last place off, and the test fails within the first hundred.
#[test]
fn json_round_trip_is_exact() {
    let mut rng = Rng(7);
    for k in 0..20_000 {
        let mut any = |scale: f64| (rng.unit() - 0.5) * scale;
        let family = match k % 4 {
            0 => Family::Poly { n: 2 + k as u32 % 5 },
            1 => Family::Rational { n: 2 + k as u32 % 3, m: 1 + k as u32 % 4 },
            2 => Family::Newton { n: 3 + k as u32 % 4 },
            _ => Family::Phoenix { p: [any(2.0), any(2.0)] },
        };
        let r = Recipe {
            family,
            c: [any(4.0), any(4.0)],
            view: View { center: [any(4.0), any(4.0)], height: any(1.0).abs() + 1e-12, angle: any(720.0) },
            max_iter: 1 + k as u32,
            look: Look { palette: "squid-ink".into(), glow: any(1.0).abs() },
        };
        let back = Recipe::from_json(&r.to_json()).unwrap();
        assert_eq!(r, back, "recipe {k}: {}", r.to_json());
    }
}

/// The exact number the referee tripped over: it must read as the double nearest to it.
#[test]
fn seventeen_digits_read_as_the_nearest_double() {
    let r = Recipe::from_json(
        r#"{"family":{"kind":"poly","n":2},"c":[0.50000000000000005,0],"center":[0,0],"height":1,"max_iter":10}"#,
    )
    .unwrap();
    assert_eq!(r.c[0].to_bits(), "0.50000000000000005".parse::<f64>().unwrap().to_bits());
    assert_eq!(r.c[0], 0.5, "0.5 + 5e-17 is nearer to 0.5 than to the next double up");
}

/// A key the recipe does not have is an error that names it: a mistyped "pallete" must not quietly
/// render in the default palette.
#[test]
fn unknown_keys_are_refused() {
    let good = r#"{"family":{"kind":"poly","n":2},"c":[0,1],"center":[0,0],"height":1,"max_iter":10,"palette":"squid-ink","glow":0.2,"angle":90}"#;
    assert_eq!(Recipe::from_json(good).unwrap().look.palette, "squid-ink");
    let err = Recipe::from_json(&good.replace("\"palette\"", "\"pallete\"")).unwrap_err();
    assert!(err.contains("unknown key \"pallete\"") && err.contains("palette"), "{err}");
    assert!(Recipe::from_json(&good.replace("\"glow\"", "\"glwo\"")).is_err());
}

/// What validation says about the look and about numbers JSON cannot spell: glow is 0 to 1, and
/// every number of a recipe is finite, phoenix's p included.
#[test]
fn validation_covers_glow_and_every_number() {
    let base = r#"{"family":{"kind":"phoenix","p":[-0.5,0.1]},"c":[0.3,0.2],"center":[0,0],"height":2,"max_iter":100"#;
    for (glow, fine) in
        [("0", true), ("1", true), ("0.35", true), ("1.01", false), ("-0.01", false), ("5", false)]
    {
        let got = Recipe::from_json(&format!("{base},\"glow\":{glow}}}"));
        assert_eq!(got.is_ok(), fine, "glow {glow}: {got:?}");
        if !fine {
            assert!(got.unwrap_err().contains("glow must be 0..=1"));
        }
    }
    let good = Recipe::from_json(&format!("{base}}}")).unwrap();
    assert_eq!((good.look.palette.as_str(), good.look.glow, good.view.angle), ("saffron-smoke", 0.35, 0.0));
    type Poke = fn(&mut Recipe, f64);
    let pokes: [(&str, Poke, &str); 8] = [
        ("c re", |r, v| r.c[0] = v, "must be finite"),
        ("c im", |r, v| r.c[1] = v, "must be finite"),
        ("center x", |r, v| r.view.center[0] = v, "must be finite"),
        ("center y", |r, v| r.view.center[1] = v, "must be finite"),
        ("height", |r, v| r.view.height = v, "must be finite"),
        ("angle", |r, v| r.view.angle = v, "must be finite"),
        ("p re", |r, v| r.family = Family::Phoenix { p: [v, 0.1] }, "p must be finite"),
        ("p im", |r, v| r.family = Family::Phoenix { p: [-0.5, v] }, "p must be finite"),
    ];
    for (what, poke, why) in pokes {
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut r = good.clone();
            poke(&mut r, bad);
            let refusal = r.validate().expect_err(what);
            assert!(refusal.contains(why), "{what} = {bad}: {refusal}");
        }
    }
}

/// A key the family does not have is refused, like a key the recipe does not have: `m` on a
/// polynomial would otherwise quietly mean nothing.
#[test]
fn a_family_takes_only_its_own_keys() {
    let recipe = |family: &str| {
        Recipe::from_json(&format!(
            r#"{{"family":{family},"c":[0.3,0.2],"center":[0,0],"height":2,"max_iter":100}}"#
        ))
    };
    for good in [
        r#"{"kind":"poly","n":2}"#,
        r#"{"kind":"rational","n":2,"m":3}"#,
        r#"{"kind":"newton","n":3}"#,
        r#"{"kind":"phoenix","p":[-0.5,0.1]}"#,
    ] {
        recipe(good).unwrap();
    }
    for bad in [
        r#"{"kind":"poly","n":2,"m":7}"#,
        r#"{"kind":"poly","n":2,"bogus":1}"#,
        r#"{"kind":"newton","n":3,"p":[0,0]}"#,
        r#"{"kind":"phoenix","p":[-0.5,0.1],"n":2}"#,
    ] {
        let refused = recipe(bad).unwrap_err();
        assert!(refused.contains("unknown field"), "{bad}: {refused}");
    }
}
