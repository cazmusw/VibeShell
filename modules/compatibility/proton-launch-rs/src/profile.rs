use crate::{fail, Result};
use serde::Deserialize;
use std::{collections::BTreeMap, ffi::OsString, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Family {
    #[default]
    Auto,
    Wineland,
    GeProton,
    WineStable,
    WineStaging,
}
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Display {
    #[default]
    Auto,
    Wayland,
    Xwayland,
}
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Logging {
    #[default]
    Default,
    Quiet,
    Debug,
}
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Toggle {
    #[default]
    Default,
    Off,
}

/// Deserialize only through parse() to enforce bounds and approved overrides.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Raw {
    runner: Family,
    display: Display,
    logging: Logging,
    dxvk: Toggle,
    vkd3d: Toggle,
    arguments: Vec<String>,
    environment: BTreeMap<String, String>,
    cwd: Option<PathBuf>,
    desktop: Option<String>,
}
#[derive(Default)]
pub struct Profile(Raw);
impl Profile {
    pub fn parse(json: &str) -> Result<Self> {
        if json.len() > 1024 * 1024 {
            return fail("Compatibility configuration too large");
        }
        let mut raw: Raw = serde_json::from_str(json)?;
        if raw.cwd.as_ref().is_some_and(|p| p.as_os_str().is_empty()) {
            raw.cwd = None;
        }
        if raw.arguments.len() > 64
            || raw
                .arguments
                .iter()
                .any(|a| a.contains('\0') || a.chars().count() > 2048)
        {
            return fail("Invalid application arguments");
        }
        if raw.environment.iter().any(|(k, v)| {
            !["LANG", "LC_ALL", "TZ", "DXVK_HUD", "WINEDEBUG"].contains(&k.as_str())
                || v.contains('\0')
                || v.chars().count() > 256
        }) {
            return fail("Unapproved environment override");
        }
        if raw
            .cwd
            .as_ref()
            .is_some_and(|p| !p.is_absolute() || !p.is_dir())
        {
            return fail("Invalid working directory");
        }
        if let Some(s) = &raw.desktop {
            fn component(x: &str) -> bool {
                (3..=4).contains(&x.len())
                    && !x.starts_with('0')
                    && x.bytes().all(|b| b.is_ascii_digit())
            }
            if !s
                .split_once('x')
                .is_some_and(|(x, y)| component(x) && component(y))
            {
                return fail("Invalid virtual desktop size");
            }
        }
        Ok(Self(raw))
    }
    pub fn family(&self) -> Family {
        self.0.runner
    }
    pub fn cwd(&self) -> Option<&std::path::Path> {
        self.0.cwd.as_deref()
    }
    /// Do not append saved arguments to an installer or approved maintenance plan.
    pub fn arguments(
        &self,
        mut exact: Vec<OsString>,
        install: bool,
        maintenance: bool,
    ) -> Vec<OsString> {
        if !install && !maintenance {
            exact.extend(self.0.arguments.iter().map(OsString::from));
        }
        if let Some(d) = self.0.desktop.as_ref().filter(|_| !maintenance) {
            exact.splice(
                ..0,
                [
                    OsString::from("explorer"),
                    format!("/desktop=Mosaic,{d}").into(),
                ],
            );
        }
        exact
    }
    pub(crate) fn env(&self) -> BTreeMap<String, String> {
        let mut env = self.0.environment.clone();
        let mut put = |k: &str, v: &str| {
            env.insert(k.into(), v.into());
        };
        match self.0.display {
            Display::Wayland => {
                put("PROTON_ENABLE_WAYLAND", "1");
                put("DISPLAY", "")
            }
            Display::Xwayland => {
                put("PROTON_ENABLE_WAYLAND", "0");
                put("WAYLAND_DISPLAY", "")
            }
            _ => {}
        }
        if matches!(self.0.dxvk, Toggle::Off) {
            put("PROTON_USE_WINED3D", "1");
        }
        if matches!(self.0.vkd3d, Toggle::Off) {
            put("WINEDLLOVERRIDES", "d3d12,d3d12core=d");
        }
        match self.0.logging {
            Logging::Quiet => {
                put("WINEDEBUG", "-all");
                put("PROTON_LOG", "0")
            }
            Logging::Debug => {
                put("WINEDEBUG", "+warn");
                put("PROTON_LOG", "1")
            }
            _ => {}
        }
        env
    }
}
