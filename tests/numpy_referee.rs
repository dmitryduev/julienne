//! Rust against numpy. `tools/referee.py` computes the iteration count of every pixel again, from
//! `docs/SPEC.md` and nothing else, and the two must agree exactly: not within a tolerance, equal.

use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use julienne::recipe::Recipe;
use julienne::render::render;

const W: usize = 160;
const H: usize = 104;
const FIXTURE: &str = "tests/fixtures/recipes.json";

#[test]
fn rust_and_numpy_agree_on_every_pixel() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let child = Command::new("uv")
        .args(["run", "tools/referee.py", FIXTURE])
        .args([W.to_string(), H.to_string()])
        .current_dir(root)
        // let uv use the system's certificate store when it fetches numpy; harmless where not needed
        .env("UV_SYSTEM_CERTS", "1")
        .output();
    let out = match child {
        Ok(out) => out,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            assert!(
                std::env::var_os("JULIENNE_REQUIRE_NUMPY").is_none(),
                "uv not found, and JULIENNE_REQUIRE_NUMPY says the referee must run"
            );
            println!("SKIP: uv not found");
            return;
        }
        Err(e) => panic!("could not run uv: {e}"),
    };
    let said = String::from_utf8_lossy(&out.stderr);
    // uv asks the package index on every run, whether numpy is in its cache or not. With no
    // network to ask, that is not a disagreement between Rust and numpy: skip, unless the
    // referee is required. (UV_OFFLINE=1 makes uv use its cache and ask nobody; with numpy not
    // in the cache it says the network was disabled, and that is the same skip.)
    let no_numpy = said.contains("Failed to fetch") || said.contains("the network was disabled");
    if !out.status.success() && no_numpy {
        assert!(
            std::env::var_os("JULIENNE_REQUIRE_NUMPY").is_none(),
            "uv could not get numpy, and JULIENNE_REQUIRE_NUMPY says the referee must run:\n{said}"
        );
        println!("SKIP: uv could not get numpy (no index in reach, or UV_OFFLINE=1 and an empty cache)");
        return;
    }
    assert!(out.status.success(), "the referee failed ({}):\n{said}", out.status);
    let numpy: Vec<Vec<u32>> =
        serde_json::from_slice(&out.stdout).expect("the referee prints a JSON list of lists");

    let fixture = std::fs::read_to_string(root.join(FIXTURE)).expect("fixture");
    let recipes: Vec<serde_json::Value> = serde_json::from_str(&fixture).expect("the fixture is a JSON list");
    assert_eq!(numpy.len(), recipes.len(), "one referee entry per recipe");

    let mut mismatches = 0;
    for (k, (entry, theirs)) in recipes.iter().zip(&numpy).enumerate() {
        let recipe = Recipe::from_json(&entry.to_string()).expect("fixture recipe");
        let ours = render(&recipe, W, H, false).n;
        assert_eq!(ours.len(), W * H, "recipe {k}: pixels rendered");
        assert_eq!(theirs.len(), W * H, "recipe {k}: pixels refereed");
        // a referee that returns a constant must not pass, nor a fixture that asks nothing
        assert!(
            theirs.iter().any(|&n| n != theirs[0]),
            "recipe {k}: every pixel has the same count, which tests nothing"
        );
        let differ: Vec<usize> = (0..W * H).filter(|&p| ours[p] != theirs[p]).collect();
        if !differ.is_empty() {
            mismatches += differ.len();
            eprintln!("recipe {k}: {} of {} pixels differ; first (pixel, rust, numpy):", differ.len(), W * H);
            for &p in differ.iter().take(8) {
                eprintln!("  ({p}, {}, {})", ours[p], theirs[p]);
            }
        }
    }
    println!("{} recipes, {} pixels compared, {mismatches} mismatches", recipes.len(), recipes.len() * W * H);
    assert_eq!(mismatches, 0, "Rust and numpy disagree");
}
