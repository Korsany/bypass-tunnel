use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

fn compress_asset(src: &str, out_name: &str, out_dir: &Path) {
    println!("cargo:rerun-if-changed={src}");
    let raw = fs::read(src).unwrap_or_else(|e| panic!("failed to read {src}: {e}"));
    let mut enc = DeflateEncoder::new(Vec::new(), Compression::best());
    enc.write_all(&raw).expect("deflate write");
    let packed = enc.finish().expect("deflate finish");
    let dst = out_dir.join(out_name);
    fs::write(&dst, &packed).unwrap_or_else(|e| panic!("failed to write {}: {e}", dst.display()));
}

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("slint compile");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    if env::var_os("CARGO_FEATURE_EMBED_LINUX").is_some()
        && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux")
    {
        compress_asset("../../core/bypassd", "bypassd.deflate", &out_dir);
    }
    if env::var_os("CARGO_FEATURE_EMBED_WINDOWS").is_some()
        && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        compress_asset("../../dist/windows/bypassd.exe", "bypassd.exe.deflate", &out_dir);
        compress_asset("../../dist/windows/wintun.dll", "wintun.dll.deflate", &out_dir);
    }

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/bypass-gui.rc");
        println!("cargo:rerun-if-changed=windows/bypass-gui.manifest");
        println!("cargo:rerun-if-changed=../packaging/windows/bypass-tunnel.ico");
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
