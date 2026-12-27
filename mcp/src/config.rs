//! `gpui-pilot.json`: how to build and start the app.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The app's folder, from the config file's own. Commands run there.
    #[serde(default)]
    pub dir: PathBuf,
    /// The package, in a workspace.
    pub package: Option<String>,
    /// The program, if the package has more than one.
    pub bin: Option<String>,
    #[serde(default = "features")]
    pub features: Vec<String>,
    /// The cargo profile, "dev" if not given.
    pub profile: Option<String>,
    /// Apart from the usual one, so the two builds don't undo each other.
    #[serde(default = "target_dir")]
    pub target_dir: String,
    /// Given to the app each time, before those of `app_start`.
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// A free port each time if not given.
    pub port: Option<u16>,
    /// Instead of `cargo build`; needs `run` too.
    pub build: Option<Vec<String>>,
    /// Instead of the program cargo built.
    pub run: Option<Vec<String>>,
}

fn features() -> Vec<String> {
    vec!["pilot".into()]
}

fn target_dir() -> String {
    "target/pilot".into()
}

impl Config {
    pub fn read(path: &Path) -> Result<Self, String> {
        let said = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
        let text = std::fs::read_to_string(path).map_err(|e| said(&e))?;
        let mut config = Self::parse(&text).map_err(|e| said(&e))?;
        let here = std::path::absolute(path).map_err(|e| said(&e))?;
        config.dir = here.parent().unwrap_or(Path::new(".")).join(&config.dir);
        Ok(config)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let config: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        for (name, list) in [("build", &config.build), ("run", &config.run)] {
            if list.as_ref().is_some_and(Vec::is_empty) {
                return Err(format!("`{name}` is empty"));
            }
        }
        if config.build.is_some() && config.run.is_none() {
            return Err("`build` needs `run`, to say what to start".into());
        }
        Ok(config)
    }

    /// The build command: the config's own, or cargo's.
    pub fn build_command(&self) -> Vec<String> {
        if let Some(build) = &self.build {
            return build.clone();
        }
        let mut c: Vec<String> = [
            "cargo",
            "build",
            "--color",
            "never",
            "--message-format",
            "json-render-diagnostics",
        ]
        .map(String::from)
        .into();
        let features = (!self.features.is_empty()).then(|| self.features.join(","));
        for (flag, value) in [
            ("--target-dir", Some(&self.target_dir)),
            ("--features", features.as_ref()),
            ("--package", self.package.as_ref()),
            ("--bin", self.bin.as_ref()),
            ("--profile", self.profile.as_ref()),
        ] {
            if let Some(value) = value {
                c.extend([flag.to_string(), value.clone()]);
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_what_is_missing() {
        let c = Config::parse("{}").unwrap();
        assert_eq!(c.features, ["pilot"]);
        assert_eq!(c.target_dir, "target/pilot");
        assert!(c.port.is_none() && c.args.is_empty());
        let build = c.build_command().join(" ");
        assert!(build.ends_with("--target-dir target/pilot --features pilot"), "{build}");
    }

    #[test]
    fn builds_what_it_says() {
        let c = Config::parse(r#"{ "package": "p", "bin": "b", "features": ["x", "y"], "profile": "fast" }"#).unwrap();
        let build = c.build_command().join(" ");
        assert!(
            build.ends_with("--features x,y --package p --bin b --profile fast"),
            "{build}"
        );
    }

    #[test]
    fn says_what_is_wrong() {
        assert!(Config::parse(r#"{ "prot": 1 }"#).unwrap_err().contains("prot"));
        assert!(Config::parse(r#"{ "build": ["make"] }"#).unwrap_err().contains("run"));
        assert!(Config::parse(r#"{ "run": [] }"#).unwrap_err().contains("empty"));
    }
}
