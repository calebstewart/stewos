//! The daemon's configuration: what to push to the device whenever it appears.
//! Written by the StewOS home-manager module; every field is optional, and an
//! unset one leaves the device's own value alone.

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub haptics: Haptics,
}

#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Haptics {
    /// 0-100; 0 turns haptic feedback off.
    pub level: Option<u8>,
}

impl Config {
    /// Read `path`; a missing file is the empty configuration.
    pub fn load(path: &Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        Self::parse(&text).with_context(|| format!("in {}", path.display()))
    }

    fn parse(text: &str) -> Result<Self> {
        let config: Config = serde_json::from_str(text)?;
        if let Some(level) = config.haptics.level.filter(|&l| l > 100) {
            bail!("haptics.level is {level}; it must be 0-100");
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(Config::parse("{}").unwrap(), Config::default());
        assert_eq!(
            Config::parse(r#"{"haptics":{"level":60}}"#)
                .unwrap()
                .haptics
                .level,
            Some(60)
        );
        assert!(Config::parse(r#"{"haptics":{"level":101}}"#).is_err());
        assert!(
            Config::parse(r#"{"haptic":{}}"#).is_err(),
            "typos are errors"
        );
    }
}
