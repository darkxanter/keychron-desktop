use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=src/ui.rs");
    println!("cargo:rerun-if-changed=qt");
    let mut build = cxx_build::bridge("src/ui.rs");
    build.file("qt/desktop.cpp").std("c++17").pic(true);
    if env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos" {
        println!("cargo:rerun-if-env-changed=QT_ROOT_DIR");
        let root = env::var_os("QT_ROOT_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let out = Command::new("brew")
                    .args(["--prefix", "qtbase"])
                    .output()
                    .expect("Install Qt 6 and set QT_ROOT_DIR to its prefix");
                assert!(
                    out.status.success(),
                    "Install qtbase with Homebrew or set QT_ROOT_DIR"
                );
                PathBuf::from(String::from_utf8(out.stdout).unwrap().trim())
            });
        let lib = root.join("lib");
        build
            .flag(format!("-F{}", lib.display()))
            .file("qt/notifications.mm")
            .flag("-fblocks");
        println!("cargo:rustc-link-search=framework={}", lib.display());
        for name in [
            "QtWidgets",
            "QtGui",
            "QtNetwork",
            "QtCore",
            "UserNotifications",
            "Foundation",
        ] {
            println!("cargo:rustc-link-lib=framework={name}");
        }
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{}", lib.display());
    } else {
        for name in ["Qt6Widgets", "Qt6Network"] {
            let qt = pkg_config::Config::new()
                .atleast_version("6.4")
                .probe(name)
                .expect("Install Qt 6 development files and pkg-config");
            build.includes(qt.include_paths);
        }
    }
    build.compile("desktop");
}
