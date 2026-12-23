package daterange_test

import (
	"testing"

	app "example.com/daterange"
)

func TestExistingClampWindow(t *testing.T) {
	start, end, err := app.ClampWindow("2021-02-01", "2021-03-01", "2020-01-01", "2030-12-31")
	if err != nil || start != "2021-02-01" || end != "2021-03-01" {
		t.Fatalf("unexpected clamp: %q %q %v", start, end, err)
	}
}

func TestReportWindow(t *testing.T) {
	start, end, err := app.ReportWindow("2018-05-01", "2032-02-01")
	if err != nil || start != "2020-01-01" || end != "2030-12-31" {
		t.Fatalf("unexpected report window: %q %q %v", start, end, err)
	}
	if _, _, err := app.ReportWindow("2024-03-01", "2024-02-01"); err == nil {
		t.Fatal("expected invalid order error")
	}
	if _, _, err := app.ReportWindow("2031-01-01", "2031-02-01"); err == nil {
		t.Fatal("expected out of window error")
	}
}
