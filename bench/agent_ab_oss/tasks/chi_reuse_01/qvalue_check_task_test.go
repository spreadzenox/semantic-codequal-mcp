package middleware

import "testing"

func TestCheckQValueTask(t *testing.T) {
	cases := []struct {
		in       string
		pos, val bool
	}{
		{"q=1.0", true, true},
		{"Q=0.5", true, true},
		{"q=0.000", false, true},
		{"q=1.1", false, false},
		{"x=0.5", false, false},
		{"q=0.1234", false, false},
	}
	for _, tc := range cases {
		p, v := CheckQValue(tc.in)
		if p != tc.pos || v != tc.val {
			t.Fatalf("%q: got (%v,%v) want (%v,%v)", tc.in, p, v, tc.pos, tc.val)
		}
	}
}
