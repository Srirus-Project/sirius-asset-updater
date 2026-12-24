use super::*;

#[test]
fn latency_has_two_decimals_and_changes_to_seconds_at_one_second() {
    let record = Record::sample();
    let template = Template::parse("${latency}").unwrap();
    for (micros, latency) in [
        (0, "0.00ms"),
        (1_234, "1.23ms"),
        (999_994, "999.99ms"),
        (999_999, "1000.00ms"),
        (1_000_000, "1.00s"),
        (61_500_000, "61.50s"),
    ] {
        let elapsed = Duration::from_micros(micros);
        assert_eq!(template.render(&record, elapsed), latency);
    }
}

#[test]
fn values_cannot_end_the_line_and_keep_every_other_character() {
    let mut escaped = String::new();
    escape_into(&mut escaped, "a\nb\r\u{1b}\\c\u{2028}雪 \"q\"");
    assert_eq!(escaped, "a\\nb\\r\\u{1b}\\\\c\\u{2028}雪 \"q\"");
}
