use super::*;

impl Record {
    /// A request that ended before its response, while the queue was full.
    pub(in crate::access_log) fn sample() -> Self {
        Self {
            timestamp: "2026-01-02T03:04:05.000006+00:00".into(),
            request_id: "00000000-0000-4000-8000-000000000001".into(),
            method: "GET".into(),
            route: "/jobs/{id}".into(),
            peer_ip: Some([127, 0, 0, 1].into()),
            client_ip: None,
            status: None,
            outcome: "cancelled",
            duration_ms: 1234,
            queue_dropped_records: 56,
        }
    }
}

#[test]
fn a_record_is_one_line_with_its_newline_in_every_format() {
    let template = "${duration_ms} ${latency} ${status} ${queue_dropped_records}";
    let template = Layout::Template(Template::parse(template).unwrap());
    for (layout, expected) in [
        (
            Layout::Json,
            r#"{"timestamp":"2026-01-02T03:04:05.000006+00:00","request_id":"00000000-0000-4000-8000-000000000001","method":"GET","route":"/jobs/{id}","peer_ip":"127.0.0.1","client_ip":null,"status":null,"outcome":"cancelled","duration_ms":1234,"queue_dropped_records":56}"#,
        ),
        (
            Layout::Text,
            r#"2026-01-02T03:04:05.000006+00:00 id=00000000-0000-4000-8000-000000000001 peer=127.0.0.1 client=- method=GET route="/jobs/{id}" status=- outcome=cancelled duration_ms=1234 queue_dropped_records=56"#,
        ),
        (template, "1234 1.23s - 56"),
    ] {
        let line = layout.line(&Record::sample(), Duration::from_millis(1234));
        assert_eq!(
            String::from_utf8(line.unwrap()).unwrap(),
            format!("{expected}\n")
        );
    }
}
