// SPDX-License-Identifier: MIT OR Apache-2.0
// Go behavioral probe harness (independently authored microprograms).
// Input: TSV lines `id<TAB>op<TAB>arg...`; output: `id<TAB><outcome JSON>`.
// Every scalar leaf is a string (floats as IEEE-754 bit hex, strings as byte hex).
package main

import (
	"encoding/hex"
	"errors"
	"fmt"
	"math"
	"os"
	"runtime"
	"slices"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"
)

type V = []any

var trace []string

type unsupported struct{}

func t(label string) { trace = append(trace, label) }

func bits(x float64) string {
	if math.IsNaN(x) {
		return "7ff8000000000000"
	}
	return fmt.Sprintf("%016x", math.Float64bits(x))
}

func I(x int64) V    { return V{"int", strconv.FormatInt(x, 10)} }
func F(x float64) V  { return V{"f64", bits(x)} }
func B(x bool) V     { return V{"bool", strconv.FormatBool(x)} }
func S(x string) V   { return V{"str", hex.EncodeToString([]byte(x))} }
func L(xs ...V) V    { out := V{"list"}; for _, x := range xs { out = append(out, x) }; return out }
func Ints(xs []int64) V {
	out := V{"list"}
	for _, x := range xs {
		out = append(out, I(x))
	}
	return out
}
func Errv(err error) V {
	if errors.Is(err, strconv.ErrRange) {
		return V{"err", "range"}
	}
	return V{"err", "syntax"}
}

type arg struct {
	i  int64
	f  float64
	s  string
	b  bool
	il []int64
	fl []float64
	sl []string
}

func parseArg(tok string) arg {
	tag, body, _ := strings.Cut(tok, ":")
	var a arg
	switch tag {
	case "i":
		a.i, _ = strconv.ParseInt(body, 10, 64)
	case "f":
		u, _ := strconv.ParseUint(body, 16, 64)
		a.f = math.Float64frombits(u)
	case "s":
		raw, _ := hex.DecodeString(body)
		a.s = string(raw)
	case "b":
		a.b = body == "1"
	case "L":
		if body != "" {
			for _, p := range strings.Split(body, ",") {
				v, _ := strconv.ParseInt(p, 10, 64)
				a.il = append(a.il, v)
			}
		}
	case "F":
		if body != "" {
			for _, p := range strings.Split(body, ",") {
				u, _ := strconv.ParseUint(p, 16, 64)
				a.fl = append(a.fl, math.Float64frombits(u))
			}
		}
	case "S":
		if body != "" {
			for _, p := range strings.Split(body, ",") {
				raw, _ := hex.DecodeString(p)
				a.sl = append(a.sl, string(raw))
			}
		}
	}
	return a
}

type node struct{ v int }

var ops = map[string]func(a []arg) V{
	// division
	"quot":  func(a []arg) V { return I(a[0].i / a[1].i) },
	"slash": func(a []arg) V { return I(a[0].i / a[1].i) },
	"rem":   func(a []arg) V { return I(a[0].i % a[1].i) },
	"fdiv":  func(a []arg) V { return F(a[0].f / a[1].f) },
	// entiers
	"add":   func(a []arg) V { return I(a[0].i + a[1].i) },
	"mul":   func(a []arg) V { return I(a[0].i * a[1].i) },
	"add32": func(a []arg) V { return I(int64(int32(a[0].i) + int32(a[1].i))) },
	"neg":   func(a []arg) V { return I(-a[0].i) },
	"parse": func(a []arg) V {
		v, err := strconv.ParseInt(a[0].s, 10, 64)
		if err != nil {
			return Errv(err)
		}
		return I(v)
	},
	"shl": func(a []arg) V { return I(a[0].i << uint64(a[1].i)) },
	"shr": func(a []arg) V { return I(a[0].i >> uint64(a[1].i)) },
	// flottants
	"fadd":  func(a []arg) V { return F(a[0].f + a[1].f) },
	"fmul":  func(a []arg) V { return F(a[0].f * a[1].f) },
	"round": func(a []arg) V { return F(math.Round(a[0].f)) },
	"ftoi":  func(a []arg) V { return I(int64(a[0].f)) },
	"fstr":  func(a []arg) V { return S(fmt.Sprint(a[0].f)) },
	// egalite
	"feq":            func(a []arg) V { return B(a[0].f == a[1].f) },
	"self_eq":        func(a []arg) V { x := a[0].f; return B(x == x) },
	"eq_int_float":   func(a []arg) V { panic(unsupported{}) },
	"eq_str_int":     func(a []arg) V { panic(unsupported{}) },
	"eq_bool_int":    func(a []arg) V { panic(unsupported{}) },
	"big_eq":         func(a []arg) V { return B(a[0].i == a[1].i) },
	"identity_fresh": func(a []arg) V { x := [1]int{1}; y := [1]int{1}; return L(B(x == y), B(&x == &y)) },
	// chaines
	"len":          func(a []arg) V { return I(int64(len(a[0].s))) },
	"cp_count":     func(a []arg) V { return I(int64(utf8.RuneCountInString(a[0].s))) },
	"first_unit":   func(a []arg) V { return I(int64(a[0].s[0])) },
	"upper":        func(a []arg) V { return S(strings.ToUpper(a[0].s)) },
	"str_eq":       func(a []arg) V { return B(a[0].s == a[1].s) },
	"str_lt":       func(a []arg) V { return B(a[0].s < a[1].s) },
	"slice_prefix": func(a []arg) V { return S(a[0].s[:a[1].i]) },
	"str_plus_int": func(a []arg) V { panic(unsupported{}) },
	// nul_et_indefini
	"missing_key": func(a []arg) V { m := map[string]int64{"a": 1}; return I(m["k"]) },
	"missing_key_soft": func(a []arg) V {
		m := map[string]int64{"a": 1}
		v, ok := m["k"]
		return L(I(v), B(ok))
	},
	"null_eq": func(a []arg) V { var p *int64; return B(p == nil) },
	"wrapped_null_is_null": func(a []arg) V {
		var p *int64
		var i any = p
		return B(i == nil)
	},
	"null_plus_one":      func(a []arg) V { var p *int64; return I(*p + 1) },
	"undefined_plus_one": func(a []arg) V { panic(unsupported{}) },
	"null_truthy":        func(a []arg) V { panic(unsupported{}) },
	"or_default":         func(a []arg) V { panic(unsupported{}) },
	"absent_default":     func(a []arg) V { panic(unsupported{}) },
	"unbound_read":       func(a []arg) V { panic(unsupported{}) },
	// tri
	"sort_ints": func(a []arg) V { xs := slices.Clone(a[0].il); slices.Sort(xs); return Ints(xs) },
	"sort_stable": func(a []arg) V {
		keys := a[0].il
		idx := make([]int64, len(keys))
		for i := range idx {
			idx[i] = int64(i)
		}
		sort.Slice(idx, func(p, q int) bool { return keys[idx[p]] < keys[idx[q]] })
		return Ints(idx)
	},
	"sort_inplace": func(a []arg) V {
		xs := slices.Clone(a[0].il)
		slices.Sort(xs)
		return L(V{"unit"}, Ints(xs))
	},
	"sort_copy": func(a []arg) V {
		xs := slices.Clone(a[0].il)
		ys := slices.Clone(xs)
		slices.Sort(ys)
		return L(Ints(ys), Ints(xs))
	},
	"sort_floats": func(a []arg) V {
		xs := slices.Clone(a[0].fl)
		sort.Float64s(xs)
		out := V{"list"}
		for _, x := range xs {
			out = append(out, F(x))
		}
		return out
	},
	"sort_strings": func(a []arg) V {
		xs := slices.Clone(a[0].sl)
		sort.Strings(xs)
		out := V{"list"}
		for _, x := range xs {
			out = append(out, S(x))
		}
		return out
	},
	// exceptions
	"finally_on_error": func(a []arg) V {
		defer t("cleanup")
		t("body")
		panic("boom")
	},
	"cleanup_lifo": func(a []arg) V {
		func() {
			defer t("c1")
			defer t("c2")
			t("body")
		}()
		return I(0)
	},
	"finally_override": func(a []arg) V { return I(finallyOverride()) },
	"index_oob":        func(a []arg) V { xs := []int64{1, 2, 3}; return I(xs[a[0].i]) },
	"parse_error": func(a []arg) V {
		v, err := strconv.Atoi(a[0].s)
		if err != nil {
			return Errv(err)
		}
		return I(int64(v))
	},
	"arg_order": func(a []arg) V {
		fa := func() int64 { t("a"); return 1 }
		fb := func() int64 { t("b"); panic("b") }
		fc := func() int64 { t("c"); return 3 }
		f := func(x, y, z int64) int64 { t("f"); return x }
		return I(f(fa(), fb(), fc()))
	},
	"error_in_cleanup": func(a []arg) V {
		defer func() { t("cleanup"); panic("second") }()
		t("body")
		panic("first")
	},
	"catch_resume": func(a []arg) V { return I(catchResume()) },
	// alias
	"assign_mutate": func(a []arg) V {
		x := []int64{1, 2, 3}
		y := x
		y[0] = 9
		return L(Ints(x), Ints(y))
	},
	"slice_mutate": func(a []arg) V {
		x := []int64{1, 2, 3}
		y := x[0:2]
		y[0] = 9
		return L(Ints(x), Ints(y))
	},
	"shallow_copy_nested": func(a []arg) V {
		x := [][]int64{{1}, {2}}
		y := make([][]int64, len(x))
		copy(y, x)
		y[0][0] = 9
		return L(Ints(x[0]), Ints(x[1]))
	},
	"append_alias": func(a []arg) V {
		x := make([]int64, 3, 10)
		y := append(x[:1], 7)
		return L(Ints(x), Ints(y))
	},
	"default_arg": func(a []arg) V { panic(unsupported{}) },
	"loop_closures": func(a []arg) V {
		var fs []func() int64
		for i := int64(0); i < 3; i++ {
			fs = append(fs, func() int64 { return i })
		}
		out := make([]int64, 0, 3)
		for _, f := range fs {
			out = append(out, f())
		}
		return Ints(out)
	},
}

func finallyOverride() (r int64) {
	defer func() { t("cleanup"); r = 2 }()
	t("body")
	return 1
}

func catchResume() (r int64) {
	defer func() {
		if recover() != nil {
			t("handler")
			r = 1
		}
	}()
	t("body")
	panic("boom")
}

type outcome struct {
	kind    string
	value   V
	message string
}

func runCase(op string, args []arg) (out outcome) {
	trace = nil
	fn, ok := ops[op]
	if !ok {
		return outcome{kind: "unsupported"}
	}
	defer func() {
		if r := recover(); r != nil {
			switch p := r.(type) {
			case unsupported:
				out = outcome{kind: "unsupported"}
			case runtime.Error:
				out = outcome{kind: "panic", message: p.Error()}
			case error:
				out = outcome{kind: "panic", message: p.Error()}
			case string:
				out = outcome{kind: "panic", message: p}
			default:
				out = outcome{kind: "panic", message: fmt.Sprint(p)}
			}
		}
	}()
	return outcome{kind: "value", value: fn(args)}
}

func quote(s string) string {
	var b strings.Builder
	b.WriteByte('"')
	for _, r := range s {
		switch {
		case r == '"' || r == '\\':
			b.WriteByte('\\')
			b.WriteRune(r)
		case r < 0x20 || r > 0x7e:
			fmt.Fprintf(&b, "\\u%04x", r)
		default:
			b.WriteRune(r)
		}
	}
	b.WriteByte('"')
	return b.String()
}

func encode(v any) string {
	switch x := v.(type) {
	case string:
		return quote(x)
	case V:
		parts := make([]string, len(x))
		for i, item := range x {
			parts[i] = encode(item)
		}
		return "[" + strings.Join(parts, ",") + "]"
	}
	panic("unencodable")
}

func encodeTrace() string {
	parts := make([]string, len(trace))
	for i, item := range trace {
		parts[i] = quote(item)
	}
	return "[" + strings.Join(parts, ",") + "]"
}

func main() {
	raw, err := os.ReadFile(os.Args[1])
	if err != nil {
		panic(err)
	}
	var lines []string
	lines = append(lines, fmt.Sprintf("#meta\t{\"machine\":%s,\"runtime\":%s,\"word_bits\":%s}",
		quote(runtime.GOARCH), quote(runtime.Version()), quote(strconv.Itoa(strconv.IntSize))))
	for _, line := range strings.Split(string(raw), "\n") {
		if line == "" {
			continue
		}
		fields := strings.Split(line, "\t")
		args := make([]arg, 0, len(fields)-2)
		for _, tok := range fields[2:] {
			args = append(args, parseArg(tok))
		}
		out := runCase(fields[1], args)
		var body string
		switch out.kind {
		case "value":
			body = fmt.Sprintf("{\"kind\":\"value\",\"trace\":%s,\"value\":%s}", encodeTrace(), encode(out.value))
		case "panic":
			body = fmt.Sprintf("{\"kind\":\"panic\",\"message\":%s,\"trace\":%s}", quote(out.message), encodeTrace())
		default:
			body = fmt.Sprintf("{\"kind\":\"unsupported\",\"trace\":%s}", encodeTrace())
		}
		lines = append(lines, fields[0]+"\t"+body)
	}
	os.Stdout.WriteString(strings.Join(lines, "\n") + "\n")
}
