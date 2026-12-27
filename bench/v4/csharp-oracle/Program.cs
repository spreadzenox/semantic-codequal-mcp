// What the C# compiler says each call of a repository calls.
//
//     oracle <root> <project or solution>...  > truth.tsv
//
// One line per call: file, first and last byte, `new` or `call`, kind of
// method, full name, parameter types, the places it is declared at, assembly,
// and for a library the parameter types of all its overloads.
using System.Text;
using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;
using Microsoft.CodeAnalysis.MSBuild;

var root = Path.GetFullPath(args[0]).TrimEnd('/') + "/";
var workspace = MSBuildWorkspace.Create();
workspace.RegisterWorkspaceFailedHandler(e => Console.Error.WriteLine(e.Diagnostic.Message.Split('\n')[0]));
var format = new SymbolDisplayFormat(
    typeQualificationStyle: SymbolDisplayTypeQualificationStyle.NameAndContainingTypesAndNamespaces,
    genericsOptions: SymbolDisplayGenericsOptions.IncludeTypeParameters,
    miscellaneousOptions: SymbolDisplayMiscellaneousOptions.UseSpecialTypes);
var seen = new HashSet<string>();
int errors = 0, files = 0;
foreach (var path in args.Skip(1))
{
    if (path.EndsWith(".sln") || path.EndsWith(".slnx")) await workspace.OpenSolutionAsync(path);
    else if (!workspace.CurrentSolution.Projects.Any(p => p.FilePath == Path.GetFullPath(path))) await workspace.OpenProjectAsync(path);
}
var offsets = new Dictionary<string, Func<int, int>>();
Func<int, int> Bytes(SyntaxTree tree)
{
    if (offsets.TryGetValue(tree.FilePath, out var known)) return known;
    var text = tree.GetText().ToString();
    var raw = File.Exists(tree.FilePath) ? File.ReadAllBytes(tree.FilePath) : [];
    var start = raw.Length > 2 && raw[0] == 0xEF && raw[1] == 0xBB && raw[2] == 0xBF ? 3 : 0;
    var map = new int[text.Length + 1];
    for (int i = 0, at = start; i <= text.Length; i++)
    {
        map[i] = at;
        if (i < text.Length)
            at += text[i] < 0x80 ? 1 : text[i] < 0x800 ? 2 : char.IsSurrogate(text[i]) ? 2 : 3;
    }
    return offsets[tree.FilePath] = i => map[i];
}
// `net10.0` before `netstandard2.0` before `net45`.
static (int, string) Age(string name)
{
    var framework = name.Contains('(') ? name[(name.IndexOf('(') + 1)..^1] : "";
    var modern = framework.StartsWith("net") && framework.Contains('.') && char.IsDigit(framework[3]);
    var version = System.Text.RegularExpressions.Regex.Match(framework, @"\d+").Value;
    return (modern ? -int.Parse(version) : framework.StartsWith("netcore") ? 1 : framework.StartsWith("netstandard") ? 2 : 3, name);
}
foreach (var project in workspace.CurrentSolution.Projects.OrderBy(p => Age(p.Name)))
{
    if (project.Language != LanguageNames.CSharp) continue;
    var compilation = await project.GetCompilationAsync();
    var wrong = compilation.GetDiagnostics().Count(d => d.Severity == DiagnosticSeverity.Error);
    errors += wrong;
    Console.Error.WriteLine($"{project.Name}: {compilation.SyntaxTrees.Count()} files, {wrong} errors");
    foreach (var tree in compilation.SyntaxTrees)
    {
        if (!tree.FilePath.StartsWith(root) || tree.FilePath.Contains("/obj/")) continue;
        files++;
        var model = compilation.GetSemanticModel(tree);
        var bytes = Bytes(tree);
        foreach (var node in tree.GetRoot().DescendantNodes())
        {
            if (node is not (InvocationExpressionSyntax or BaseObjectCreationExpressionSyntax or ConstructorInitializerSyntax or PrimaryConstructorBaseTypeSyntax)) continue;
            var info = model.GetSymbolInfo(node);
            var symbol = info.Symbol as IMethodSymbol;
            var made = node is BaseObjectCreationExpressionSyntax ? "new" : "call";
            // The newest framework that compiles a call speaks for it.
            if (!seen.Add($"{tree.FilePath}:{node.Span}:{made}")) continue;
            var head = $"{tree.FilePath[root.Length..]}\t{bytes(node.Span.Start)}\t{bytes(node.Span.End)}\t{made}";
            if (symbol == null)
            {
                var isName = node is InvocationExpressionSyntax { Expression: IdentifierNameSyntax { Identifier.Text: "nameof" } };
                Console.WriteLine($"{head}\t{(isName ? "nameof" : "?")}\t{info.CandidateReason}\t\t");
                continue;
            }
            symbol = (symbol.ReducedFrom ?? symbol).OriginalDefinition;
            symbol = symbol.PartialDefinitionPart ?? symbol;
            string Types(IMethodSymbol m) => string.Join("|", m.Parameters.Select(p => p.Type.ToDisplayString(format)));
            var types = Types(symbol);
            var places = symbol.DeclaringSyntaxReferences
                .Concat(symbol.PartialImplementationPart?.DeclaringSyntaxReferences ?? [])
                .Where(r => r.SyntaxTree.FilePath.StartsWith(root))
                .Select(r => $"{r.SyntaxTree.FilePath[root.Length..]}:{Bytes(r.SyntaxTree)(r.Span.Start)}");
            var assembly = symbol.ContainingAssembly?.Name;
            // The overloads this version of the library has.
            var all = places.Any() ? "" : string.Join(";", symbol.ContainingType?.GetMembers(symbol.Name).OfType<IMethodSymbol>().Select(Types) ?? []);
            Console.WriteLine($"{head}\t{symbol.MethodKind}\t{symbol.ContainingType?.ToDisplayString(format)}.{symbol.Name}\t{types}\t{string.Join(" ", places)}\t{assembly}\t{all}");
        }
    }
}
Console.Error.WriteLine($"{files} files, {errors} errors");
