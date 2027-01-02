import com.sun.source.tree.*;
import com.sun.source.util.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.util.*;
import javax.lang.model.element.*;
import javax.tools.*;

/**
 * What the compiler of Java says each call reaches, for `compare_calls.py`:
 *
 *     java Calls.java REPOSITORY CLASSPATH FOLDER... > truth.tsv
 *
 * One line per call: file, start and end in bytes, target, place of its definition, kind.
 * The sources are read and typed; nothing is run, no annotation processor either.
 */
public class Calls {
    static Path root;
    static Trees trees;
    static SourcePositions at;
    static final Map<CompilationUnitTree, int[]> BYTES = new HashMap<>();

    public static void main(String[] args) throws Exception {
        root = Path.of(args[0]).toRealPath();
        List<Path> files = new ArrayList<>();
        for (int i = 2; i < args.length; i++) {
            try (var all = Files.walk(root.resolve(args[i]))) {
                all.filter(p -> p.toString().endsWith(".java") && !p.endsWith("module-info.java")).forEach(files::add);
            }
        }
        JavaCompiler compiler = ToolProvider.getSystemJavaCompiler();
        var errors = new DiagnosticCollector<JavaFileObject>();
        var manager = compiler.getStandardFileManager(errors, null, StandardCharsets.UTF_8);
        List<String> options = List.of("-proc:none", "-cp", args[1], "-Xmaxerrs", "10000", "-nowarn");
        JavacTask task = (JavacTask) compiler.getTask(null, manager, errors, options, null, manager.getJavaFileObjectsFromPaths(files));
        trees = Trees.instance(task);
        at = trees.getSourcePositions();
        List<CompilationUnitTree> units = new ArrayList<>();
        task.parse().forEach(units::add);
        task.analyze();
        PrintStream out = new PrintStream(new BufferedOutputStream(System.out), false, StandardCharsets.UTF_8);
        for (CompilationUnitTree unit : units) {
            new Reader(unit, out).scan(unit, null);
        }
        out.flush();
        long failed = errors.getDiagnostics().stream().filter(d -> d.getKind() == Diagnostic.Kind.ERROR).count();
        System.err.println(files.size() + " files, " + failed + " errors of the compiler");
    }

    /** The place in bytes of each character. */
    static int[] bytes(CompilationUnitTree unit) {
        return BYTES.computeIfAbsent(unit, u -> {
            try {
                CharSequence text = u.getSourceFile().getCharContent(true);
                int[] places = new int[text.length() + 1];
                int n = 0;
                for (int i = 0; i < text.length(); i++) {
                    char c = text.charAt(i);
                    places[i] = n;
                    // The two halves of a pair are two bytes each.
                    n += c < 0x80 ? 1 : c < 0x800 || Character.isSurrogate(c) ? 2 : 3;
                }
                places[text.length()] = n;
                return places;
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        });
    }

    static String file(CompilationUnitTree unit) {
        return root.relativize(Path.of(unit.getSourceFile().toUri())).toString();
    }

    static String name(Element e) {
        if (e instanceof TypeElement type) {
            String whole = type.getQualifiedName().toString();
            return whole.isEmpty() ? "?." + type.getSimpleName() : whole;
        }
        Element owner = e.getEnclosingElement();
        boolean made = e.getKind() == ElementKind.CONSTRUCTOR;
        return name(owner) + "." + (made ? owner.getSimpleName() : e.getSimpleName());
    }

    static class Reader extends TreePathScanner<Void, Void> {
        final CompilationUnitTree unit;
        final PrintStream out;

        Reader(CompilationUnitTree unit, PrintStream out) {
            this.unit = unit;
            this.out = out;
        }

        @Override
        public Void visitMethodInvocation(MethodInvocationTree node, Void nothing) {
            String select = node.getMethodSelect().toString();
            boolean again = select.equals("this") || select.equals("super") || select.endsWith(".super");
            say(node, trees.getElement(getCurrentPath()), again);
            return super.visitMethodInvocation(node, nothing);
        }

        @Override
        public Void visitNewClass(NewClassTree node, Void nothing) {
            Element made = trees.getElement(getCurrentPath());
            if (node.getClassBody() != null) {
                // The constructor of the class it extends, by its name alone.
                Element base = trees.getElement(new TreePath(getCurrentPath(), node.getIdentifier()));
                line(node, base == null ? "" : built(base), "", base == null ? "invalid" : "method", false);
            } else {
                say(node, made, false);
            }
            return super.visitNewClass(node, nothing);
        }

        String built(Element type) {
            for (Element e : type.getEnclosedElements()) {
                if (e.getKind() == ElementKind.CONSTRUCTOR && written(e) && type.getKind() != ElementKind.INTERFACE) {
                    return name(e);
                }
            }
            return name(type);
        }

        /** A constructor or a method somebody wrote, or one of a library. */
        boolean written(Element e) {
            TreePath path = trees.getPath(e);
            TreePath owner = trees.getPath(e.getEnclosingElement());
            return owner == null || path != null && at.getEndPosition(path.getCompilationUnit(), path.getLeaf()) >= 0;
        }

        void say(Tree node, Element target, boolean again) {
            boolean known = target != null && target.asType().getKind() != javax.lang.model.type.TypeKind.ERROR
                && (target.getKind() == ElementKind.METHOD || target.getKind() == ElementKind.CONSTRUCTOR);
            if (!known) {
                line(node, "", "", "invalid", again);
                return;
            }
            TreePath path = trees.getPath(target);
            if (!written(target)) {
                line(node, name(target.getEnclosingElement()), "", "method", again);
            } else if (path == null) {
                line(node, name(target), "", "method", again);
            } else {
                long start = at.getStartPosition(path.getCompilationUnit(), path.getLeaf());
                long line = path.getCompilationUnit().getLineMap().getLineNumber(start);
                line(node, name(target), file(path.getCompilationUnit()) + ":" + line, "method", again);
            }
        }

        void line(Tree node, String name, String place, String kind, boolean again) {
            long start = at.getStartPosition(unit, node), end = at.getEndPosition(unit, node);
            if (start < 0 || end < 0) {
                return;
            }
            int[] bytes = bytes(unit);
            // `super(x);` is a statement of its own: we count its semicolon.
            int last = bytes[(int) end];
            if (again) {
                try {
                    CharSequence text = unit.getSourceFile().getCharContent(true);
                    int i = (int) end;
                    while (i < text.length() && text.charAt(i) != ';') i++;
                    last = bytes[Math.min(i + 1, text.length())];
                } catch (IOException e) {
                    throw new UncheckedIOException(e);
                }
            }
            out.println(file(unit) + "\t" + bytes[(int) start] + "\t" + last + "\t" + name + "\t" + place + "\t" + kind);
        }
    }
}
