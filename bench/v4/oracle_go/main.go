// Oracle: who is called, according to go/types.
//
//	cd oracle_go && go build -o /tmp/oracle . && cd <repository> && /tmp/oracle > calls.tsv
//
// Prints one line per call of the module in the current directory, test files
// included: file, start, end, target, place of its definition, kind. The names
// are spelled as `resolve_bench --dump` spells them. Nothing of the repository
// runs, but the modules it needs must already be downloaded.
package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/importer"
	"go/parser"
	"go/token"
	"go/types"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
)

type pkg struct {
	ImportPath string
	Name       string
	Dir        string
	ForTest    string
	Export     string
	DepOnly    bool
	Standard   bool
	GoFiles    []string
	CgoFiles   []string
	ImportMap  map[string]string
}

var (
	root   string
	out    = bufio.NewWriter(os.Stdout)
	exports = map[string]string{}
)

func fail(err error) {
	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}

func main() {
	defer out.Flush()
	var err error
	root, err = os.Getwd()
	fail(err)
	args := append([]string{"list", "-e", "-test", "-deps", "-export",
		"-json=ImportPath,Name,Dir,ForTest,Export,DepOnly,Standard,GoFiles,CgoFiles,ImportMap"}, os.Args[1:]...)
	if len(os.Args) == 1 {
		args = append(args, "./...")
	}
	cmd := exec.Command("go", args...)
	cmd.Stderr = os.Stderr
	pipe, err := cmd.StdoutPipe()
	fail(err)
	fail(cmd.Start())
	var own []pkg
	tested := map[string]bool{}
	for d := json.NewDecoder(pipe); ; {
		var p pkg
		if err := d.Decode(&p); err == io.EOF {
			break
		} else {
			fail(err)
		}
		exports[p.ImportPath] = p.Export
		if p.DepOnly && p.ForTest == "" || p.Standard || strings.HasSuffix(p.ImportPath, ".test") {
			continue
		}
		if !strings.HasPrefix(p.Dir, root) {
			continue
		}
		own = append(own, p)
		if p.ForTest != "" && !strings.HasSuffix(p.Name, "_test") {
			tested[p.Dir] = true
		}
	}
	cmd.Wait()
	for _, p := range own {
		// The variant with its tests holds the plain package too.
		if p.ForTest == "" && tested[p.Dir] {
			continue
		}
		if p.ForTest != "" && strings.Fields(p.ImportPath)[0] != p.ForTest && !strings.HasSuffix(p.Name, "_test") {
			continue
		}
		check(p)
	}
}

func check(p pkg) {
	fset := token.NewFileSet()
	var files []*ast.File
	for _, name := range append(p.GoFiles, p.CgoFiles...) {
		if !filepath.IsAbs(name) {
			name = filepath.Join(p.Dir, name)
		}
		file, err := parser.ParseFile(fset, name, nil, parser.SkipObjectResolution)
		if file == nil {
			fmt.Fprintln(os.Stderr, err)
			continue
		}
		files = append(files, file)
	}
	lookup := func(path string) (io.ReadCloser, error) {
		if to, ok := p.ImportMap[path]; ok {
			path = to
		}
		if exports[path] == "" {
			return nil, fmt.Errorf("no export data for %s", path)
		}
		return os.Open(exports[path])
	}
	info := &types.Info{
		Types:      map[ast.Expr]types.TypeAndValue{},
		Uses:       map[*ast.Ident]types.Object{},
		Selections: map[*ast.SelectorExpr]*types.Selection{},
	}
	errors := 0
	conf := types.Config{
		Importer:    importer.ForCompiler(fset, "gc", lookup),
		FakeImportC: true,
		Error: func(err error) {
			if errors++; errors < 4 {
				fmt.Fprintln(os.Stderr, err)
			}
		},
	}
	conf.Check(strings.Fields(p.ImportPath)[0], fset, files, info)
	place := func(pos token.Pos) string {
		at := fset.Position(pos)
		rel, err := filepath.Rel(root, at.Filename)
		if !pos.IsValid() || err != nil || strings.HasPrefix(rel, "..") {
			return ""
		}
		return fmt.Sprintf("%s:%d", rel, at.Line)
	}
	for _, file := range files {
		path, _ := filepath.Rel(root, fset.Position(file.Package).Filename)
		ast.Inspect(file, func(n ast.Node) bool {
			call, ok := n.(*ast.CallExpr)
			if !ok {
				return true
			}
			name, where, kind := target(info, call.Fun, place)
			fmt.Fprintf(out, "%s\t%d\t%d\t%s\t%s\t%s\n", path,
				fset.Position(call.Pos()).Offset, fset.Position(call.End()).Offset, name, where, kind)
			return true
		})
	}
}

func dotted(p *types.Package) string {
	if p == nil {
		return "builtin"
	}
	return strings.ReplaceAll(strings.TrimSuffix(p.Path(), " "), "/", ".")
}

func named(t types.Type) string {
	if p, ok := types.Unalias(t).(*types.Pointer); ok {
		t = p.Elem()
	}
	switch t := types.Unalias(t).(type) {
	case *types.Named:
		return dotted(t.Obj().Pkg()) + "." + t.Obj().Name()
	case *types.Basic:
		if t.Kind() == types.UnsafePointer {
			return "unsafe.Pointer"
		}
		return "builtin." + t.Name()
	}
	return "?" + types.TypeString(t, nil)
}

func target(info *types.Info, fun ast.Expr, place func(token.Pos) string) (name, where, kind string) {
	fun = ast.Unparen(fun)
	tv := info.Types[fun]
	if tv.IsType() {
		return named(tv.Type), "", "conversion"
	}
	switch f := fun.(type) {
	case *ast.IndexExpr:
		if _, value := info.Types[f.Index]; value && info.Types[f.Index].IsType() {
			return target(info, f.X, place)
		}
	case *ast.IndexListExpr:
		return target(info, f.X, place)
	case *ast.FuncLit:
		return "func", place(f.Pos()), "closure"
	}
	var object types.Object
	switch f := fun.(type) {
	case *ast.Ident:
		object = info.Uses[f]
	case *ast.SelectorExpr:
		object = info.Uses[f.Sel]
		if s := info.Selections[f]; s != nil {
			object = s.Obj()
		}
	}
	switch o := object.(type) {
	case nil:
		if tv.Type == nil || tv.Type == types.Typ[types.Invalid] {
			return "", "", "invalid"
		}
		return "", "", "value"
	case *types.Builtin:
		return "builtin." + o.Name(), "", "builtin"
	case *types.Var:
		return o.Name(), place(o.Pos()), "value"
	case *types.Func:
		o = o.Origin()
		name = dotted(o.Pkg()) + "." + o.Name()
		kind = "function"
		if recv := o.Signature().Recv(); recv != nil {
			kind = "method"
			if types.IsInterface(recv.Type()) {
				kind = "interface"
			}
			name = named(recv.Type()) + "." + o.Name()
		}
		return name, place(o.Pos()), kind
	}
	return "", "", "invalid"
}
