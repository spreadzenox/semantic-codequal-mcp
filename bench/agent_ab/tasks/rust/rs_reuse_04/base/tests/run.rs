use app::report::report_window;
use app::window::clamp_window;

#[test]
fn existing_clamp_window() {
    let (start, end) = clamp_window("2021-02-01", "2021-03-01", "2020-01-01", "2030-12-31").unwrap();
    assert_eq!((start.as_str(), end.as_str()), ("2021-02-01", "2021-03-01"));
}

#[test]
fn report_window_clamps() {
    let (start, end) = report_window("2018-05-01", "2032-02-01").unwrap();
    assert_eq!((start.as_str(), end.as_str()), ("2020-01-01", "2030-12-31"));
    assert!(report_window("2024-03-01", "2024-02-01").is_err());
    assert!(report_window("2031-01-01", "2031-02-01").is_err());
}
