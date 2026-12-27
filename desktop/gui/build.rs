use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint compile");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/bypass-gui.rc");
        println!("cargo:rerun-if-changed=windows/bypass-gui.manifest");
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
        let res_obj = out_dir.join("bypass-gui-res.o");
        let windres = ["x86_64-w64-mingw32-windres", "windres"]
            .into_iter()
            .find(|bin| Command::new(bin).arg("--version").output().is_ok())
            .expect("windres not found (needed to embed Windows UAC manifest)");
        let status = Command::new(windres)
            .args(["-O", "coff", "-i", "windows/bypass-gui.rc", "-o"])
            .arg(&res_obj)
            .status()
            .expect("failed to run windres");
        assert!(status.success(), "windres failed");
        println!("cargo:rustc-link-arg-bins={}", res_obj.display());
    }
}
