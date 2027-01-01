//! Golden test comparing core-rs::router against Go core/pkg/router.
use bypass_core::router::{default_policy, parse_policy_json, Decision, FlowCaps, Policy};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    default_smart: Policy,
    default_awg_all: Policy,
    default_dpi_only: Policy,
    cases: Vec<Case>,
    parse_cases: Vec<ParseCase>,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    policy: Policy,
    domain: String,
    ip: String,
    port: u16,
    proto: String,
    pkg: String,
    caps: FlowCaps,
    want: Decision,
}

#[derive(Deserialize)]
struct ParseCase {
    name: String,
    raw_json: String,
    want_err: bool,
    #[serde(default)]
    policy: Option<Policy>,
    #[serde(default)]
    probe_host: String,
    #[serde(default)]
    probe_caps: FlowCaps,
    #[serde(default)]
    probe_want: Decision,
}

#[test]
fn router_matches_go() {
    let raw = include_str!("golden/router.json");
    let g: Golden = serde_json::from_str(raw).unwrap();

    assert_eq!(default_policy("smart"), g.default_smart, "default smart mismatch");
    assert_eq!(default_policy("awg_all"), g.default_awg_all, "default awg_all mismatch");
    assert_eq!(default_policy("dpi_only"), g.default_dpi_only, "default dpi_only mismatch");

    // Roundtrip JSON + required AI domain injection on parse
    let parsed = parse_policy_json(&default_policy("smart").to_json().unwrap()).unwrap();
    assert!(parsed.is_ai_domain("gemini.google.com"));
    assert!(parsed.is_ai_domain("robinfrontend-pa.googleapis.com"));

    assert_eq!(g.cases.len(), 28);
    for c in g.cases {
        let got = c.policy.decide_flow(&c.domain, &c.ip, c.port, &c.proto, &c.pkg, c.caps);
        assert_eq!(got, c.want, "case {}", c.name);
    }

    assert_eq!(g.parse_cases.len(), 8);
    for pc in g.parse_cases {
        match parse_policy_json(&pc.raw_json) {
            Err(e) => assert!(pc.want_err, "parse case {} unexpectedly failed: {e}", pc.name),
            Ok(got) => {
                assert!(!pc.want_err, "parse case {} unexpectedly succeeded", pc.name);
                assert_eq!(got, pc.policy.unwrap(), "parse case {} policy mismatch", pc.name);
                if !pc.probe_host.is_empty() {
                    let dec = got.decide_flow(&pc.probe_host, "", 443, "tcp", "", pc.probe_caps);
                    assert_eq!(dec, pc.probe_want, "parse case {} probe mismatch", pc.name);
                }
            }
        }
    }
}
