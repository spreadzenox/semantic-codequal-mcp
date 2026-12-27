// Package everything uses the whole language.
package everything

import "fmt"
import (
	"net/http"
	. "math"
	_ "embed"
	str "strings"
	local "./sibling"
)

const Pi, E float64 = 3.14, 2.71
const (
	Red Color = iota
	Green
	_
	Blue = 1 << (10 * iota)
)

var single = 1
var a, b int
var (
	c, d = 1, "two"
	e    []string
)

type Color int
type Alias = map[string][]int
type (
	Handler func(w http.ResponseWriter, r *http.Request) error
	Set[T comparable] map[T]struct{}
	Vec[T any]        = []T
)

type Base struct{}
type Shape struct {
	Base
	*http.Client `json:",inline"`
	Stack[int]
	Name, Title string `json:"name,omitempty" db:"n \"q\""`
	odd         int    "plain tag"
	inner       struct {
		X int // comment
	}
	fn    func(int, ...string) (n int, err error)
	array [3 + 2]byte
	in    <-chan int
	out   chan<- *Shape
	both  chan struct{}
}

type Number interface {
	~int | ~int64 | float64
	fmt.Stringer
	comparable
	Method(a, b int, rest ...string) (int, error)
	Plain()
}

type Stack[T any] struct{ items []T }

func (s *Stack[T]) Push(item T)     { s.items = append(s.items, item) }
func (Stack[T]) Len() (n int)       { return }
func (c Color) String() string      { return [...]string{"red", 1: "green"}[c] }
func external(x int, y float64) int // in assembly

func Map[K comparable, V any, R int | string](in map[K]V, f func(K, V) R) (out []R, err error) {
	defer func() {
		if r := recover(); r != nil {
			err = fmt.Errorf("bad %v", r)
		}
	}()
	for k, v := range in {
		out = append(out, f(k, v))
	}
	return out, nil
}

func flow(xs []int, ch chan int, x any, args ...string) (int, string) {
outer:
	for i := 0; i < len(xs); i++ {
		for {
			if i%2 == 0 {
				continue outer
			} else if j := i * 2; j > 3 {
				break outer
			} else {
				goto end
			}
		}
	}
	for len(xs) > 0 {
		xs = xs[1:]
	}
	for range 10 {
	}
	for i := range 10 {
		_ = i
	}
	for i = range xs {
	}
	for v := range seq(func(yield func(int) bool) { yield(1) }) {
		print(v)
	}
	for ; ; {
		break
	}
	switch y := x.(type) {
	case nil:
	case int, *Shape:
		fmt.Println(y)
	case func(int) error, []string, map[string]int:
	default:
	}
	switch z := 1; x.(type) {
	}
	switch v := f(); v {
	case 1, 2:
		fallthrough
	case 3:
		return 0, ""
	default:
		v--
	}
	switch {
	case a > b:
	}
	select {
	case v := <-ch:
		_ = v
	case v, ok := <-ch:
		_, _ = v, ok
	case xs[0] = <-ch:
	case <-ch:
	case ch <- 1:
	default:
	}
	select {}
	go func() { ch <- 1 }()
	defer close(ch)
	var local struct{ A, B int }
	type inner struct{ v int }
	p := &Shape{Name: "x", inner: struct{ X int }{X: 1}}
	pts := []Point{{1, 2}, {X: 3, Y: 4}}
	m := map[string]Point{"a": {1, 2}, key: {}}
	mk := map[Point]string{{1, 2}: "a"}
	n := new(Shape)
	n2, n3 := new(Stack[int]), new([]int)
	mm := make(map[string]int, 10)
	bs, fl := []byte("s"), float64(1)
	iface := (*Shape)(nil)
	s, ok := x.(fmt.Stringer)
	_, ok = x.(interface{ Foo() })
	if _, ok := x.(int); !ok && (a|b&c^d&^a) != 0 || a<<1>>2 >= -b-+c/^d%2 {
	}
	a, b = b, a
	a <<= 1
	b &^= 2
	*p = Shape{}
	full := xs[1:2:3]
	all := xs[:]
	call(args...)
	Map[string, int, int](mm, nil)
	g := Map[string, int, int]
	h := Of[int](1) + table[i](2)
	r, im, hex, raw := 'a', 2i, 0x1p-2, `raw
string`
	http.HandleFunc("/", func(w http.ResponseWriter, _ *http.Request) {})
	{
		nested := pkg.Of[Shape](1)
	}
end:
	return 1, "é\n"
}

func values(d int) *int {
	return call(new(f(-d).UTC()), new(uint64(1)), new(3), new(g(new(4))))
}
