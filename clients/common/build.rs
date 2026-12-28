use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=WIRELOOM_BUILD_VERSION");
    println!("cargo:rerun-if-env-changed=WIRELOOM_GIT_SHA");

    let build_ver = std::env::var("WIRELOOM_BUILD_VERSION")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());

    let git_sha = std::env::var("WIRELOOM_GIT_SHA")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .or_else(|| {
            Command::new("git")
                .args(["rev-parse", "--short=7", "HEAD"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "dev".to_string());

    println!("cargo:rustc-env=WIRELOOM_BUILD_VERSION={build_ver}");
    println!("cargo:rustc-env=WIRELOOM_GIT_SHA={git_sha}");
}
