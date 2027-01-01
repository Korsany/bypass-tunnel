use bypass_core::config::parse_zip;
use std::io::Write;

#[test]
fn reads_only_conf_entries() {
    let path = std::env::temp_dir().join(format!("bypass-core-{}.zip", std::process::id()));
    let mut z = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.start_file("dir/a.CONF", opts).unwrap();
    z.write_all(include_bytes!("golden/plain.conf")).unwrap();
    z.start_file("readme.txt", opts).unwrap();
    z.write_all(b"not a profile").unwrap();
    z.finish().unwrap();
    let got = parse_zip(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "a.CONF");
}
