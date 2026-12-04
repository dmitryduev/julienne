//! A recipe is everything needed to redraw a picture: the map, its parameter, the view, the colours.
//! It is a small JSON, and the same recipe at the same pixel size gives the same bytes.

use serde::{Deserialize, Serialize};

/// The maps. `c` in [`Recipe`] is the complex parameter of each.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Family {
    /// z -> z^n + c
    Poly { n: u32 },
    /// z -> z^n + c / z^m
    Rational { n: u32, m: u32 },
    /// z -> z - c (z^n - 1) / (n z^(n-1)): Newton's method for z^n = 1, relaxed by c (c = 1 is the plain method)
    Newton { n: u32 },
    /// z_{k+1} = z_k^2 + c + p z_{k-1}, with z_{-1} = 0
    Phoenix { p: [f64; 2] },
}

impl Family {
    /// Short name, used in file names and on screen.
    pub fn name(&self) -> String {
        match self {
            Family::Poly { n } => format!("z^{n}+c"),
            Family::Rational { n, m } => format!("z^{n}+c/z^{m}"),
            Family::Newton { n } => format!("newton z^{n}-1"),
            Family::Phoenix { .. } => "phoenix".into(),
        }
    }

    /// For file names.
    pub fn slug(&self) -> String {
        match self {
            Family::Poly { n } => format!("z{n}"),
            Family::Rational { n, m } => format!("rational{n}{m}"),
            Family::Newton { n } => format!("newton{n}"),
            Family::Phoenix { .. } => "phoenix".into(),
        }
    }

    /// Order of the rotation about the origin that every member of the family has, whatever `c` is.
    /// z^n + c sends z and wz to the same point when w^n = 1; z^n + c/z^m sends wz to w^n times
    /// where it sends z when w^(n+m) = 1; Newton for z^n - 1 permutes the roots; phoenix has none.
    pub fn free_rotation(&self) -> u32 {
        match *self {
            Family::Poly { n } | Family::Newton { n } => n,
            Family::Rational { n, m } => n + m,
            Family::Phoenix { .. } => 1,
        }
    }
}

/// Where the camera is: the centre of the frame, the height of the frame in plane units (the width
/// follows from the pixel aspect, so a wider screen sees more to the sides), and a rotation in degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub center: [f64; 2],
    pub height: f64,
    #[serde(default)]
    pub angle: f64,
}

fn default_palette() -> String {
    "saffron-smoke".into()
}
fn default_glow() -> f64 {
    0.35
}

/// How the field becomes colour. See `colour.rs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Look {
    #[serde(default = "default_palette")]
    pub palette: String,
    /// Strength of the distance-estimate glow along the set, 0 (off) to 1.
    #[serde(default = "default_glow")]
    pub glow: f64,
}

impl Default for Look {
    fn default() -> Self {
        Look { palette: default_palette(), glow: default_glow() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recipe {
    pub family: Family,
    pub c: [f64; 2],
    #[serde(flatten)]
    pub view: View,
    pub max_iter: u32,
    #[serde(flatten, default)]
    pub look: Look,
}

impl Recipe {
    /// The whole set of z^2 + c, centred.
    pub fn quadratic(re: f64, im: f64) -> Recipe {
        Recipe {
            family: Family::Poly { n: 2 },
            c: [re, im],
            view: View { center: [0.0, 0.0], height: 2.6, angle: 0.0 },
            max_iter: 300,
            look: Look::default(),
        }
    }

    /// Recipes come from files people edit, so check before iterating.
    pub fn validate(&self) -> Result<(), String> {
        let deg = |n: u32, what: &str| {
            if (2..=8).contains(&n) { Ok(()) } else { Err(format!("{what} must be 2..=8, got {n}")) }
        };
        match self.family {
            Family::Poly { n } | Family::Newton { n } => deg(n, "n")?,
            Family::Rational { n, m } => {
                deg(n, "n")?;
                if !(1..=8).contains(&m) {
                    return Err(format!("m must be 1..=8, got {m}"));
                }
            }
            Family::Phoenix { p } => {
                if !p.iter().all(|v| v.is_finite()) {
                    return Err("p must be finite".into());
                }
            }
        }
        let finite = self.c.iter().chain(&self.view.center).chain([&self.view.height, &self.view.angle]);
        if !finite.clone().all(|v| v.is_finite()) {
            return Err("c, center, height and angle must be finite".into());
        }
        if self.view.height <= 0.0 {
            return Err("height must be positive".into());
        }
        if !(1..=100_000).contains(&self.max_iter) {
            return Err(format!("max_iter must be 1..=100000, got {}", self.max_iter));
        }
        if !(0.0..=1.0).contains(&self.look.glow) {
            return Err("glow must be 0..=1".into());
        }
        if crate::colour::palette(&self.look.palette).is_none() {
            return Err(format!(
                "unknown palette {:?}; known: {}",
                self.look.palette,
                crate::colour::PALETTES.iter().map(|p| p.name).collect::<Vec<_>>().join(", ")
            ));
        }
        Ok(())
    }

    pub fn from_json(s: &str) -> Result<Recipe, String> {
        const KEYS: [&str; 8] = ["family", "c", "center", "height", "angle", "max_iter", "palette", "glow"];
        let value: serde_json::Value = serde_json::from_str(s).map_err(|e| e.to_string())?;
        // a mistyped "pallete" must not quietly mean the default palette
        if let Some(key) = value.as_object().and_then(|o| o.keys().find(|k| !KEYS.contains(&k.as_str()))) {
            return Err(format!("unknown key {key:?} in the recipe; the keys are {}", KEYS.join(", ")));
        }
        let r: Recipe = serde_json::from_value(value).map_err(|e| e.to_string())?;
        r.validate()?;
        Ok(r)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a recipe is plain data")
    }
}
