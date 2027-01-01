fn main() {
    let files = [
        "../core/pkg/dpi/ciadpi_conev.c",
        "../core/pkg/dpi/ciadpi_desync.c",
        "../core/pkg/dpi/ciadpi_extend.c",
        "../core/pkg/dpi/ciadpi_main.c",
        "../core/pkg/dpi/ciadpi_mpool.c",
        "../core/pkg/dpi/ciadpi_packets.c",
        "../core/pkg/dpi/ciadpi_proxy.c",
    ];
    for f in &files {
        println!("cargo:rerun-if-changed={f}");
    }
    println!("cargo:rerun-if-changed=../core/pkg/dpi/ciadpi_bridge.h");

    cc::Build::new()
        .files(&files)
        .include("../core/cgo/ciadpi")
        .include("../core/pkg/dpi")
        .flag("-std=c99")
        .flag("-D_DEFAULT_SOURCE")
        .opt_level(2)
        .warnings(false)
        .compile("ciadpi_bridge");
}
