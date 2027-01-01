//! Expected files are produced by the Go code: core/cmd/configgolden.
use bypass_core::config::parse_conf;

#[test]
fn matches_go() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");
    let mut seen = 0;
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "conf") {
            continue;
        }
        let name = path.file_name().unwrap().to_str().unwrap();
        let got = parse_conf(name, &std::fs::read(&path).unwrap())
            .and_then(|c| c.to_uapi(""))
            .unwrap_or_else(|e| format!("ERR {e}\n"));
        let want = std::fs::read_to_string(path.with_extension("out")).unwrap();
        assert_eq!(got, want, "{name}");
        seen += 1;
    }
    assert_eq!(seen, 9);
}
