//! Golden test comparing core-rs::router against Go core/pkg/router.
use bypass_core::router::{default_policy, parse_policy_json, Decision, FlowCaps, Policy};
use serde::Deserialize;

#[derive(Deserialize)]
struct Golden {
    default_smart: Policy,
    default_awg_all: Policy,
    default_dpi_only: Policy,
    cases: Vec<Case>,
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
}
