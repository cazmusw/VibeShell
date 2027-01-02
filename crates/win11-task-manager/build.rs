use std::{env, process::Command};

fn main() {
    // Nix libraries live outside the dynamic loader's default search paths.
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux")
        || env::var_os("HOST") != env::var_os("TARGET")
    {
        return;
    }

    for key in ["PKG_CONFIG", "PKG_CONFIG_PATH", "PKG_CONFIG_LIBDIR"] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let tool = env::var_os("PKG_CONFIG").unwrap_or_else(|| "pkg-config".into());
    let Ok(output) = Command::new(tool).args(["--libs-only-L", "gtk4"]).output() else {
        return;
    };
    if output.status.success() {
        for flag in String::from_utf8_lossy(&output.stdout).split_whitespace() {
            if let Some(path) = flag
                .strip_prefix("-L")
                .filter(|p| p.starts_with("/nix/store/"))
            {
                println!("cargo:rustc-link-arg=-Wl,-rpath,{path}");
            }
        }
    }
}
