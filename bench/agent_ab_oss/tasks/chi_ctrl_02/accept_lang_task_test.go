package middleware

import "testing"

func TestPrimaryAcceptLanguageTask(t *testing.T) {
	if got := PrimaryAcceptLanguage(" fr-FR;q=0.9, en-US;q=0.8 "); got != "fr-fr" {
		t.Fatalf("got %q", got)
	}
	if got := PrimaryAcceptLanguage(" , ;q=0.5 "); got != "" {
		t.Fatalf("got %q", got)
	}
}
