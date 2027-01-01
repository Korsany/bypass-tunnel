//! Golden test comparing core-rs::doh wire helpers against Go core/pkg/doh.
use bypass_core::doh::{
    cname_only_miss, empty_answer, extract_first_ipv4, extract_ipv4_answers, min_ttl,
    parse_question, rcode, read_name, servfail,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct DohGolden {
    names: Vec<NameCase>,
    questions: Vec<QuestionCase>,
    responses: Vec<RespCase>,
    replies: Vec<ReplyCase>,
}

#[derive(Deserialize)]
struct NameCase {
    name: String,
    hex: String,
    offset: usize,
    want: String,
    want_end: usize,
    want_err: String,
}

#[derive(Deserialize)]
struct QuestionCase {
    name: String,
    hex: String,
    want_name: String,
    want_qtype: u16,
    want_qcls: u16,
    want_end: usize,
    want_err: String,
}

#[derive(Deserialize)]
struct RespCase {
    name: String,
    hex: String,
    qtype: u16,
    want_rcode: i32,
    want_min_ttl: u32,
    want_cname_only: bool,
    want_ipv4_answers: Vec<String>,
    want_first_ipv4: String,
}

#[derive(Deserialize)]
struct ReplyCase {
    name: String,
    query_hex: String,
    qend: usize,
    want_servfail: String,
    want_empty: String,
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn doh_matches_go() {
    let g: DohGolden = serde_json::from_str(include_str!("golden/doh.json")).unwrap();

    for tc in g.names {
        let data = unhex(&tc.hex);
        match read_name(&data, tc.offset) {
            Ok((got, end)) => {
                assert!(tc.want_err.is_empty(), "name {}: expected err {}", tc.name, tc.want_err);
                assert_eq!(got, tc.want, "name {}", tc.name);
                assert_eq!(end, tc.want_end, "name {} end", tc.name);
            }
            Err(e) => {
                assert_eq!(e, tc.want_err, "name {} err", tc.name);
            }
        }
    }

    for tc in g.questions {
        let data = unhex(&tc.hex);
        match parse_question(&data) {
            Ok(q) => {
                assert!(tc.want_err.is_empty(), "question {}: expected err {}", tc.name, tc.want_err);
                assert_eq!(q.name, tc.want_name, "question {} name", tc.name);
                assert_eq!(q.qtype, tc.want_qtype, "question {} qtype", tc.name);
                assert_eq!(q.qcls, tc.want_qcls, "question {} qcls", tc.name);
                assert_eq!(q.end, tc.want_end, "question {} end", tc.name);
            }
            Err(e) => {
                assert_eq!(e, tc.want_err, "question {} err", tc.name);
            }
        }
    }

    for tc in g.responses {
        let data = unhex(&tc.hex);
        assert_eq!(rcode(&data), tc.want_rcode, "resp {} rcode", tc.name);
        assert_eq!(min_ttl(&data), tc.want_min_ttl, "resp {} min_ttl", tc.name);
        assert_eq!(cname_only_miss(&data, tc.qtype), tc.want_cname_only, "resp {} cname_only", tc.name);
        let got_ans: Vec<String> = extract_ipv4_answers(&data).into_iter().map(|ip| ip.to_string()).collect();
        assert_eq!(got_ans, tc.want_ipv4_answers, "resp {} ipv4_answers", tc.name);
        let got_first = extract_first_ipv4(&data).map(|ip| ip.to_string()).unwrap_or_default();
        assert_eq!(got_first, tc.want_first_ipv4, "resp {} first_ipv4", tc.name);
    }

    for tc in g.replies {
        let q = unhex(&tc.query_hex);
        let got_sf = servfail(&q).map(|b| to_hex(&b)).unwrap_or_default();
        assert_eq!(got_sf, tc.want_servfail, "reply {} servfail", tc.name);
        let got_em = empty_answer(&q, tc.qend).map(|b| to_hex(&b)).unwrap_or_default();
        assert_eq!(got_em, tc.want_empty, "reply {} empty", tc.name);
    }
}
