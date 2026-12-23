use app::{summarize, summarize_filtered, Transaction};

fn sample() -> Vec<Transaction> {
    vec![
        Transaction { id: 1, currency: "USD".to_string(), amount_cents: 1200, status: "posted".to_string() },
        Transaction { id: 2, currency: "USD".to_string(), amount_cents: 800, status: "declined".to_string() },
        Transaction { id: 3, currency: "EUR".to_string(), amount_cents: 500, status: "posted".to_string() },
    ]
}

#[test]
fn existing_summarize() {
    let got = summarize(&sample());
    assert_eq!(got["USD"].count, 2);
    assert_eq!(got["USD"].total_cents, 2000);
    assert_eq!(got["EUR"].count, 1);
}

#[test]
fn filtered_summarize() {
    let got = summarize_filtered(&sample(), "USD", false).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got["USD"].count, 1);
    assert_eq!(got["USD"].total_cents, 1200);
    assert!(summarize_filtered(&sample(), "", true).is_err());
}
